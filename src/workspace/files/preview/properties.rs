//! The card with all facts about one item or about the chosen ones. What the
//! list knows comes from the list, the rest from the reads of the details.
use super::*;
use crate::theme::size::{BUTTON, INNER};
use crate::workspace::{
    chrome::{Face, Shown},
    controls::{
        self, Button,
        picture::{Layout, TOP, contains},
        sheet::{
            Sheet as Drawn,
            properties::{Body, Card, Fact, Group, STEP},
        },
    },
};
use new_win::files::Entry;
use std::{
    cell::Cell,
    cmp::Reverse,
    collections::{BTreeMap, HashMap},
    os::windows::fs::MetadataExt,
    rc::Weak,
    time::SystemTime,
};
use windows::Win32::{
    Foundation::POINT, Graphics::Gdi::ScreenToClient, Storage::FileSystem::*,
    UI::WindowsAndMessaging::*,
};

/// The most kinds of files that are named for several items.
const KINDS: usize = 5;
/// Around the words of a command of the card.
const PAD: i32 = 12;
/// From words to words it is 36, as in every row without frames.
pub(super) const GAP: i32 = 36 - 2 * PAD;

/// The first mark stands under the names of the facts, so there is a little
/// less around the words.
pub(super) fn command_width(name: &str) -> i32 {
    controls::command_width(name, true) - 2 * (16 - PAD)
}

/// What the card keeps while its facts are read again.
#[derive(Default)]
pub(in crate::workspace::files) struct View {
    pub(super) offset: Cell<i32>,
    /// The farthest offset, and how much of the body is on show.
    room: Cell<(i32, i32)>,
    layout: Cell<Option<Layout>>,
    left: Rc<Cell<bool>>,
    wheel: i32,
    /// The mouse was pressed beside the card.
    pressed: bool,
    /// The path has just been put on the clipboard.
    copied: bool,
    /// The folder is being drawn as it looks under the card.
    pub(super) aside: bool,
    pub(super) sum: Option<sum::Sum>,
    /// Why the last command did nothing.
    pub(super) refused: Option<String>,
}

struct Facts {
    /// The name and what it is, as two lines.
    head: [Fact; 2],
    picture: (Shown, Weak<Surface>),
    mark: (&'static str, u32),
    groups: Vec<Group>,
}

impl Facts {
    /// All of them for a screen reader and for the clipboard.
    fn text(&self, win: &Window) -> String {
        let title = win.tr("Properties", "Властивості");
        let mut lines = vec![title.to_owned(), String::new()];
        let facts = self.groups.iter().flat_map(|group| &group.facts);
        for (name, value) in self.head.iter().chain(facts) {
            if name.is_empty() {
                lines.push(value.clone());
            } else if !value.is_empty() {
                lines.push(format!("{name}    {value}"));
            }
        }
        lines.join("\r\n")
    }
}

/// "21 705 523" in Ukrainian and "21,705,523" in English.
fn grouped(n: u64, uk: bool) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(if uk { '\u{a0}' } else { ',' });
        }
        out.push(digit);
    }
    out
}

/// "20,7 МБ (21 705 523 байти)", or only the bytes while they are few.
fn exact(win: &Window, n: u64) -> String {
    let unit = win.noun(n, ["byte", "bytes"], ["байт", "байти", "байтів"]);
    let all = format!("{} {unit}", grouped(n, win.uk()));
    match n {
        ..1024 => all,
        _ => format!("{} ({all})", bytes(n, win.uk())),
    }
}

fn size_title(win: &Window) -> &'static str {
    win.tr("Size", "Розмір")
}

fn reading(win: &Window) -> String {
    win.tr("Reading…", "Читаю…").into()
}

fn location(win: &Window, folder: &Path) -> Fact {
    let title = win.tr("Location", "Розташування");
    (title, folder.to_string_lossy().into_owned())
}

fn general(win: &Window, facts: Vec<Fact>) -> Group {
    let title = win.tr("General", "Загальні");
    Group { title, facts }
}

/// Without the dates their places stay, because they are being read.
fn times(win: &Window, times: Option<[Option<SystemTime>; 2]>) -> Group {
    let titles = [win.tr("Created", "Створено"), win.tr("Modified", "Змінено")];
    let facts = match times {
        None => titles.map(|title| (title, String::new())).into(),
        Some(times) => titles
            .into_iter()
            .zip(times)
            .filter_map(|(title, time)| Some((title, local::full_date(time?, win.uk())?)))
            .collect(),
    };
    let title = win.tr("Time", "Час");
    Group { title, facts }
}

/// Windows uses the mark "read-only" of a folder for its own purposes.
fn attributes(win: &Window, flags: Option<u32>, folder: bool) -> Group {
    let names = [
        (
            FILE_ATTRIBUTE_READONLY,
            ("Read-only", "Лише для читання"),
            ("read-only", "лише для читання"),
        ),
        (
            FILE_ATTRIBUTE_HIDDEN,
            ("Hidden", "Прихований"),
            ("hidden", "прихований"),
        ),
        (
            FILE_ATTRIBUTE_SYSTEM,
            ("System", "Системний"),
            ("system", "системний"),
        ),
    ];
    let value = flags.map(|flags| {
        let mut value = String::new();
        for (flag, first, next) in names {
            if flags & flag.0 == 0 || folder && flag == FILE_ATTRIBUTE_READONLY {
                continue;
            }
            if value.is_empty() {
                value.push_str(win.tr(first.0, first.1));
            } else {
                value.push_str(", ");
                value.push_str(win.tr(next.0, next.1));
            }
        }
        match value.is_empty() {
            true => win.tr("None", "Немає").into(),
            false => value,
        }
    });
    let title = win.tr("Attributes", "Атрибути");
    Group {
        title: "",
        facts: vec![(title, value.unwrap_or_default())],
    }
}

fn content_title(win: &Window, entry: &Entry) -> &'static str {
    let path = Path::new(&entry.name);
    match Kind::of(path) {
        None if KindFilter::of(entry) == KindFilter::Images => win.tr("Image", "Зображення"),
        // All that is known of another file is that it is only in the cloud.
        None => "",
        Some(Kind::Document) => win.tr("Document", "Документ"),
        Some(Kind::Archive) => win.tr("Archive", "Архів"),
        Some(Kind::Text) => win.tr("Text", "Текст"),
        Some(Kind::Media) if local::media::kind(path) == Some(local::media::Kind::Video) => {
            win.tr("Video", "Відео")
        }
        Some(Kind::Media) => win.tr("Audio", "Аудіо"),
    }
}

impl Files {
    pub(in crate::workspace::files) fn facts_shown(&self) -> bool {
        matches!(self.preview, Some(Preview::Properties | Preview::Link(_)))
    }

    /// The content of the chosen file is wanted, also while the folder under
    /// the card is drawn again.
    pub(in crate::workspace::files) fn facts_wanted(&self) -> bool {
        self.facts_shown() || self.facts.aside
    }

    /// How much is in a folder. It is known late, so nothing may stand below.
    fn folder_size(&self, win: &Window, lines: &[String; 6], groups: &mut Vec<Group>) {
        let facts = self.measured(win, lines);
        if !facts.is_empty() {
            let title = win.tr("Contents", "Вміст");
            groups.push(Group { title, facts });
        }
    }

    fn measured(&self, win: &Window, lines: &[String; 6]) -> Vec<Fact> {
        // The old failure does not matter while the folder is measured again.
        let pane = self.pane();
        let measurement = pane
            .measurement()
            .filter(|m| !(pane.measuring_selected() && matches!(m, Measurement::Unavailable)));
        let mut fields = details::folder_size(win, &lines[2], measurement);
        fields.extend(details::disk_field(win, measurement));
        fields.retain(|field| field.value != "—");
        let mut facts: Vec<_> = fields.into_iter().map(|f| (f.title, f.value)).collect();
        let Some(Measurement::Ready(size, time) | Measurement::Old(size, time)) = measurement
        else {
            return facts;
        };
        if let (Some(n), Some(fact)) = (size.exact_bytes(), facts.first_mut()) {
            fact.1 = exact(win, n);
        }
        let title = match measurement {
            Some(Measurement::Old(..)) => win.tr("Out of date", "Застаріло"),
            _ => win.tr("Measured", "Обчислено"),
        };
        facts.extend(local::full_date(time, win.uk()).map(|date| (title, date)));
        if size.skipped > 0 {
            let skipped = grouped(size.skipped as u64, win.uk());
            facts.push((win.tr("Skipped", "Пропущено"), skipped));
        }
        facts
    }

    /// What the file says about itself, and at the end the program that opens
    /// it. Both are known later, so nothing may stand below them.
    fn content(&self, win: &Window, entry: &Entry, groups: &mut Vec<Group>) {
        let fields = self.content_fields(win);
        let facts: Vec<_> = fields.into_iter().map(|f| (f.title, f.value)).collect();
        if !facts.is_empty() {
            let title = content_title(win, entry);
            groups.push(Group { title, facts });
        }
        let reading = matches!(self.detail_image(win), gallery::DetailImage::Reading);
        let app = self.about(win).and_then(|about| about.app.clone());
        let app = app.map(|app| (win.tr("Application", "Програма"), app));
        let origin = self.about(win).and_then(|about| about.origin.clone());
        let origin = origin.map(|site| {
            let site = match site.is_empty() {
                true => win.tr("the internet", "інтернету").into(),
                false => site,
            };
            (win.tr("Downloaded from", "Завантажено з"), site)
        });
        for fact in app.into_iter().chain(origin).filter(|_| !reading) {
            match groups.last_mut() {
                Some(last) if last.title.is_empty() => last.facts.push(fact),
                _ => groups.push(Group {
                    title: "",
                    facts: vec![fact],
                }),
            }
        }
    }

    fn entry_facts(&self, win: &Window, lines: &[String; 6]) -> Option<Facts> {
        let entry = self.pane().entry()?;
        let path = self.pane().path().unwrap_or_default();
        let size = entry.size.map(|n| (size_title(win), exact(win, n)));
        let mut first: Vec<_> = size.into_iter().collect();
        first.push(location(win, path.parent().unwrap_or(&path)));
        let mut groups = vec![
            general(win, first),
            times(win, Some([entry.created, entry.modified])),
            attributes(win, Some(entry.attributes), entry.folder),
        ];
        if entry.folder {
            self.folder_size(win, lines, &mut groups);
        }
        self.content(win, entry, &mut groups);
        Some(Facts {
            head: [
                (win.tr("Name", "Ім’я"), lines[0].clone()),
                (win.tr("Type", "Тип"), lines[1].clone()),
            ],
            picture: self.sign(self.cover(win, &self.detail_image(win)), entry.folder),
            mark: model::entry_icon(entry),
            groups,
        })
    }

    /// The kinds of the chosen items, the most frequent first.
    fn kinds(&self, win: &Window) -> Fact {
        let pane = self.pane();
        let mut same = HashMap::new();
        for &row in &pane.selection.rows {
            if let Some(e) = pane.view.entry(row) {
                let kind = (e.folder, e.link, e.extension());
                same.entry(kind).or_insert((e, 0)).1 += 1;
            }
        }
        let mut named = BTreeMap::<_, usize>::new();
        for (entry, count) in same.into_values() {
            *named.entry(view::entry_type(win, entry)).or_default() += count;
        }
        let mut kinds: Vec<_> = named.into_iter().collect();
        kinds.sort_by_key(|(_, count)| Reverse(*count));
        if let [(kind, _)] = kinds.as_slice() {
            return (win.tr("Type", "Тип"), kind.clone());
        }
        let rest: usize = kinds.iter().skip(KINDS).map(|(_, count)| count).sum();
        kinds.truncate(KINDS);
        if rest > 0 {
            kinds.push((win.tr("other", "інші").into(), rest));
        }
        let kinds = kinds
            .iter()
            .map(|(kind, count)| format!("{kind} ({count})"));
        let kinds = kinds.collect::<Vec<_>>().join(", ");
        (win.tr("Types", "Типи"), kinds)
    }

    fn group_facts(&self, win: &Window, sum: GroupSummary, lines: &[String; 6]) -> Facts {
        let pane = self.pane();
        let count = pane.selection.rows.len();
        let some = (1..count).contains(&sum.known);
        let size = match sum.known {
            0 => win.tr("Unknown", "Невідомий").into(),
            _ => exact(win, u64::try_from(sum.bytes).unwrap_or(u64::MAX)),
        };
        let title = match some {
            true => win.tr("Known size", "Відомий розмір"),
            false => size_title(win),
        };
        let mut facts = vec![(title, size)];
        if some {
            let of = win.tr("of", "із");
            let known = format!("{} {of} {count}", sum.known);
            facts.push((win.tr("Known for", "Відомо для"), known));
        }
        facts.extend([self.kinds(win), location(win, &pane.location.path)]);
        Facts {
            head: [
                (win.tr("Selected", "Вибрано"), bin::noun(win, count)),
                ("", lines[1].clone()),
            ],
            picture: (Shown::File, Weak::new()),
            mark: ("\u{e8c8}", 0xc0c0c0),
            groups: vec![general(win, facts)],
        }
    }

    fn link_facts(&self, win: &Window, link: &LinkProperties, lines: &[String; 6]) -> Facts {
        let path = link.item.path();
        let folder = link.item.is_directory();
        let name = path.file_name().unwrap_or(path.as_os_str());
        let named = Entry::named(name.to_owned(), folder, 0, None);
        // Only a result of a search is in the list with its own data.
        let listed = self.pane().entry();
        let place = location(win, path.parent().unwrap_or(path));
        let mut facts = Vec::new();
        let mut groups = Vec::new();
        let mut picture = (Shown::File, Weak::new());
        match &link.result {
            Some(Err(issue)) => {
                facts.extend([("", links::reason(win, issue).into()), place]);
            }
            result => {
                let meta = result.as_ref().and_then(|result| result.as_ref().ok());
                if !folder {
                    let size = meta.map(|meta| exact(win, meta.len()));
                    facts.push((size_title(win), size.unwrap_or_else(|| reading(win))));
                }
                facts.push(place);
                let dates = meta.map(|meta| [meta.created().ok(), meta.modified().ok()]);
                let mut dates = times(win, dates);
                if folder && meta.is_none() {
                    dates.facts[0].1 = reading(win);
                }
                let flags = meta.map(|meta| meta.file_attributes());
                groups = vec![dates, attributes(win, flags, folder)];
                if let Some(entry) = listed {
                    if folder {
                        self.folder_size(win, lines, &mut groups);
                    }
                    self.content(win, entry, &mut groups);
                }
                picture = self.sign(self.cover(win, &self.detail_image(win)), folder);
            }
        }
        groups.insert(0, general(win, facts));
        if folder {
            picture.0 = Shown::Folder;
        }
        Facts {
            head: [
                (win.tr("Name", "Ім’я"), name.to_string_lossy().into_owned()),
                (win.tr("Type", "Тип"), view::entry_type(win, &named)),
            ],
            picture,
            mark: model::entry_icon(&named),
            groups,
        }
    }

    pub(in crate::workspace::files) fn layout_facts(&mut self, win: &Window) -> bool {
        if !self.facts_shown() {
            return false;
        }
        self.look_behind(win, false, None);
        let (w, h) = win.size();
        veil(win, |id| {
            matches!(
                id,
                PROPERTIES | PIC_ROUTE | operations::SHOW_ITEM | CARD_SUM | CARD_TRUST
            )
        });
        self.detail(win);
        win.place(PROPERTIES, 0, TOP, w, h - TOP);
        self.layout_tabs(win, w);
        self.refresh_cached_views(win);
        true
    }

    /// `lines` is what the details say about the choice.
    pub(in crate::workspace::files) fn show_facts(&self, win: &Window, lines: &[String; 6]) {
        let facts = match (&self.preview, self.pane().group_summary()) {
            (Some(Preview::Link(link)), _) => Some(self.link_facts(win, link, lines)),
            (_, Some(sum)) => Some(self.group_facts(win, sum, lines)),
            _ => self.entry_facts(win, lines),
        };
        let Some(mut facts) = facts else { return };
        facts.groups.extend(self.sum_groups(win));
        let text = facts.text(win);
        let size = win.size();
        let body = Body::new(facts.groups, Card::width(size.0));
        let layout = Card::layout(size, win.dpi(), &body);
        let (room, limit) = Card::room(layout, &body);
        let state = &self.facts;
        state.room.set((limit, room));
        state.offset.set(state.offset.get().min(limit));
        let before = state.layout.replace(Some(layout));
        if before.is_none_or(|before| before.outline() != layout.outline()) {
            // The commands move together with the end of the card.
            win.turn_page();
        }
        self.facts_buttons(win, layout);
        let behind = self.behind.as_ref();
        let [(_, name), (_, kind)] = facts.head;
        let card = Card {
            layout,
            name,
            kind,
            picture: facts.picture,
            mark: facts.mark,
            body,
            offset: state.offset.get(),
            behind: behind.and_then(|behind| behind.under(layout.outline(), win.dpi())),
            left: state.left.clone(),
        };
        win.draw_button(
            PROPERTIES,
            &text,
            Button {
                sheet: Some(Rc::new(Drawn::Properties(card))),
                ..Default::default()
            },
        );
    }

    /// The item on the card, when its folder is not the one on screen.
    fn elsewhere(&self) -> Option<Item> {
        let Some(Preview::Link(link)) = &self.preview else {
            return None;
        };
        let pane = self.pane();
        let here = !pane.is_page() && link.item.path().parent() == Some(&pane.location.path);
        let gone = matches!(link.result, Some(Err(_)));
        (!here && !gone && !link.item.is_directory()).then(|| link.item.clone())
    }

    fn facts_buttons(&self, win: &Window, l: Layout) {
        let close = win.tr("Close properties", "Закрити властивості");
        win.tool(PREVIEW_BUTTON, Face::SideTool, "\u{e8bb}", close, false);
        win.enable(PREVIEW_BUTTON, true);
        win.place(PREVIEW_BUTTON, l.x + l.width - 44, l.y + 16, 30, 30);
        let usual = match self.pane().grouped() {
            true => win.tr("Copy paths", "Копіювати шляхи"),
            false => win.tr("Copy path", "Копіювати шлях"),
        };
        let (glyph, name) = match self.facts.copied {
            true => ("\u{e73e}", win.tr("Copied", "Скопійовано")),
            false => ("\u{e71b}", usual),
        };
        let width = command_width;
        let (x, y) = (l.x + INNER - PAD, Card::foot(l));
        win.tool(PIC_ROUTE, Face::Quiet, glyph, name, false);
        // Either name leaves the next command in its place.
        win.place(PIC_ROUTE, x, y, width(usual), BUTTON);
        let mut x = x + width(usual) + GAP;
        if self.elsewhere().is_some() {
            let name = win.tr("Show in folder", "Показати в папці");
            win.tool(operations::SHOW_ITEM, Face::Quiet, "\u{e8b7}", name, false);
            win.place(operations::SHOW_ITEM, x, y, width(name), BUTTON);
            x += width(name) + GAP;
        } else {
            if win.focused() == operations::SHOW_ITEM {
                win.focus(PROPERTIES);
            }
            win.hide(operations::SHOW_ITEM);
        }
        self.place_sum_commands(win, x, y, l.x + l.width - INNER + PAD);
    }

    pub(in crate::workspace::files) fn copy_facts_path(&mut self, win: &Window) {
        self.facts.copied = match &self.preview {
            Some(Preview::Link(link)) => context::copy_path(win, link.item.path()),
            _ => self.copy_chosen_path(win),
        };
        if self.facts.copied {
            win.timer(COPIED_TIMER, super::picture::COPIED);
        }
        self.detail(win);
    }

    pub(in crate::workspace::files) fn show_facts_folder(&mut self, win: &Window) {
        if let Some(item) = self.elsewhere() {
            self.end_preview(win);
            self.read_link(win, item);
        }
    }

    /// The button has its usual name again.
    pub(super) fn forget_copied_path(&mut self, win: &Window) {
        let sum = self.forget_copied_sum();
        if (std::mem::take(&mut self.facts.copied) || sum) && self.facts_shown() {
            self.detail(win);
        }
    }

    fn scroll_facts(&self, win: &Window, by: i32) {
        let offset = &self.facts.offset;
        let next = (offset.get() + by).clamp(0, self.facts.room.get().0);
        if offset.replace(next) != next {
            self.detail(win);
        }
    }

    pub(in crate::workspace::files) fn facts_key(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        id: u16,
        mods: Modifiers,
    ) -> Option<bool> {
        if !self.facts_shown() {
            return None;
        }
        if key == VK_RETURN && mods.alt {
            self.leave_page(win);
            return Some(true);
        }
        if mods.alt
            || !matches!(
                id,
                PROPERTIES
                    | PREVIEW_BUTTON
                    | PIC_ROUTE
                    | operations::SHOW_ITEM
                    | CARD_SUM
                    | CARD_TRUST
            )
        {
            return None;
        }
        if key == VK_C && mods.ctrl {
            if mods.shift {
                self.copy_facts_path(win);
            } else {
                context::copy_text(win, win.value(PROPERTIES));
            }
            return Some(true);
        }
        if !mods.plain() {
            return None;
        }
        let (limit, room) = self.facts.room.get();
        let by = match key {
            // The card itself has nothing to press.
            VK_RETURN if id == PROPERTIES => return Some(true),
            VK_SPACE if id != PROPERTIES => return Some(false),
            VK_UP => -STEP,
            VK_DOWN => STEP,
            VK_PRIOR => STEP - room,
            VK_NEXT => room - STEP,
            VK_HOME => -limit,
            VK_END => limit,
            _ => return None,
        };
        self.scroll_facts(win, by);
        Some(true)
    }

    pub(in crate::workspace::files) fn facts_pointer(
        &mut self,
        win: &Window,
        id: u16,
        msg: &MSG,
    ) -> bool {
        let layout = self.facts.layout.get().filter(|_| self.facts_shown());
        let Some(layout) = layout else {
            return false;
        };
        let up = msg.message == WM_LBUTTONUP;
        match msg.message {
            WM_MOUSEWHEEL => {
                // A touch pad sends small parts of a step.
                self.facts.wheel -= 3 * STEP * i32::from((msg.wParam.0 >> 16) as i16);
                let by = self.facts.wheel / 120;
                self.facts.wheel %= 120;
                self.scroll_facts(win, by);
                true
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP => {
                let mut at: POINT = msg.pt;
                let own = id == PROPERTIES
                    && unsafe { ScreenToClient(win.child(PROPERTIES), &mut at) }.as_bool();
                let beside = own && !contains(layout.body(), at);
                let pressed = std::mem::replace(&mut self.facts.pressed, beside && !up);
                if up && beside && pressed {
                    self.leave_page(win);
                } else if own && !up {
                    win.focus(PROPERTIES);
                }
                own
            }
            // It was released outside of the window.
            WM_MOUSEMOVE if msg.wParam.0 & 1 == 0 => {
                self.facts.pressed = false;
                false
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests;
