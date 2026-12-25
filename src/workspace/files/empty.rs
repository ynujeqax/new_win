use super::*;
use crate::{
    theme::size,
    workspace::{
        chrome::{Face, Text},
        controls,
    },
};
use std::borrow::Cow;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Empty {
    Filter,
    Hidden,
    Folder,
    Unavailable,
    Partial,
    /// Pages with nothing to arrange yet.
    Home,
    Favorites,
    Label,
    /// The files with a label are not found yet.
    Search(&'static str),
    /// The saved lists cannot be shown.
    Unread(&'static str),
}

/// The heading with its sign above it, and alone in a low pane.
const HEAD: i32 = 68;
const LOW_HEAD: i32 = 24;
const LINE: i32 = 20;

/// From the end of the note to the first button. The smallest tiled pane
/// leaves 112 px, just enough for a sentence of two lines.
fn below(head: i32, lines: i32) -> i32 {
    if head == LOW_HEAD && lines > 1 {
        10
    } else {
        25
    }
}

/// The height of everything in the middle, with the buttons one below another.
fn height(head: i32, lines: i32, buttons: i32) -> i32 {
    let some = match buttons {
        0 => 0,
        n => below(head, lines) + n * (size::BUTTON + size::FRAMES) - size::FRAMES,
    };
    head + 5 + lines * LINE + some
}

/// How many rows the buttons take: one beside another, or one below another in
/// a narrow pane. None when only one of them has room.
fn rows(widths: &[i32], w: i32, h: i32) -> Option<i32> {
    let count = widths.len() as i32;
    let beside = widths.iter().sum::<i32>() + (count - 1) * size::FRAMES;
    if count < 2 || beside <= w - 24 {
        return Some(count.min(1));
    }
    (height(HEAD, 1, count) <= h).then_some(count)
}

/// Whether a note is longer than the place for one line.
fn long(note: &str, width: i32) -> bool {
    controls::themed(|t, dpi, _| {
        let text = crate::ink::measure(t.body, note).map_or(0, |(w, _)| w);
        text * 96 > width * dpi.max(96) as i32
    })
}

/// A sign, a heading and a sentence in the middle of free space.
/// Returns where a button below them starts.
pub(super) fn notice(
    win: &Window,
    area: [i32; 4],
    mark: &'static str,
    words: [&str; 2],
    button: bool,
) -> i32 {
    notice_with(win, area, mark, words, i32::from(button))
}

fn notice_with(
    win: &Window,
    [x, y, w, h]: [i32; 4],
    mark: &'static str,
    [title, note]: [&str; 2],
    buttons: i32,
) -> i32 {
    let tall = h >= 180;
    let head = if tall { HEAD } else { LOW_HEAD };
    let two = long(note, w - 24) && height(head, 2, buttons) <= h;
    let lines = if two { 2 } else { 1 };
    let above = if tall { 23 } else { 0 };
    let top = y + ((h - height(head, lines, buttons)) / 2 - above).max(0);
    win.lettering(
        EMPTY_TITLE,
        if tall {
            Text::CenterMark(mark)
        } else {
            Text::CenterTitle
        },
    );
    win.text(EMPTY_TITLE, title);
    win.place(EMPTY_TITLE, x + 12, top, w - 24, head);
    win.text(EMPTY_NOTE, note);
    win.place(EMPTY_NOTE, x + 12, top + head + 5, w - 24, lines * LINE);
    top + head + 5 + lines * LINE + below(head, lines)
}

/// The beginning of a name that is too long for a sentence.
fn short(name: &str, most: usize) -> Cow<'_, str> {
    if name.chars().count() <= most {
        return name.into();
    }
    let begin: String = name.chars().take(most - 1).collect();
    format!("{}…", begin.trim_end()).into()
}

impl Empty {
    /// What can be done here, the main action first.
    fn buttons(self, win: &Window, pane: &Pane) -> Vec<(u16, &'static str, &'static str)> {
        let mut buttons = Vec::new();
        let deeper = !pane.is_page() && !pane.depth.active();
        // Below this folder there may be more. A label has a page for that.
        if self == Self::Filter
            && deeper
            && (pane.kind != KindFilter::All || !pane.filter.trim().is_empty())
        {
            let name = win.tr("Search subfolders", "Шукати в підпапках");
            buttons.push((EMPTY_SEARCH, "\u{e721}", name));
        }
        buttons.push(match self {
            Self::Filter => (
                EMPTY_CLEAR,
                "\u{e894}",
                win.tr("Clear filter", "Очистити фільтр"),
            ),
            Self::Hidden => (
                EMPTY_HIDDEN,
                "\u{e890}",
                win.tr("Show hidden", "Показати приховані"),
            ),
            Self::Unavailable => (
                EMPTY_ADDRESS,
                "\u{e70f}",
                win.tr("Edit path", "Змінити адресу"),
            ),
            Self::Partial | Self::Unread(_) => {
                (EMPTY_RETRY, "\u{e72c}", win.tr("Refresh", "Оновити"))
            }
            Self::Folder => (EMPTY_CREATE, "\u{e8f4}", win.tr("New folder", "Нова папка")),
            Self::Favorites => (
                EMPTY_PICK,
                "\u{e710}",
                win.tr("Choose a file", "Вибрати файл"),
            ),
            Self::Home | Self::Label | Self::Search(_) => return buttons,
        });
        buttons
    }

    pub(super) fn mark(self) -> &'static str {
        match self {
            Self::Filter => "\u{f002}",
            Self::Hidden => "\u{ed1a}",
            Self::Folder => "\u{e838}",
            Self::Unavailable | Self::Partial | Self::Unread(_) => "\u{e7ba}",
            Self::Home => "\u{e718}",
            Self::Favorites => "\u{e734}",
            Self::Label => "\u{e8ec}",
            Self::Search(_) => "\u{e721}",
        }
    }

    pub(super) fn title(self, win: &Window) -> &'static str {
        match self {
            Self::Filter => win.tr("No matches", "Збігів немає"),
            Self::Hidden => win.tr("All items are hidden", "Усі об’єкти приховані"),
            Self::Folder => win.tr("This folder is empty", "Папка порожня"),
            Self::Unavailable => win.tr("Folder unavailable", "Папка недоступна"),
            Self::Partial => win.tr("Some items are unavailable", "Деякі об’єкти недоступні"),
            Self::Home => win.tr("Nothing is pinned", "Закріплених папок немає"),
            Self::Favorites => win.tr("No favorites yet", "В обраному ще порожньо"),
            Self::Label => win.tr("No files with this label", "Немає файлів із цією міткою"),
            Self::Search(text) | Self::Unread(text) => text,
        }
    }
}

impl Empty {
    /// What to do about it.
    pub(super) fn hint(self, win: &Window) -> &'static str {
        match self {
            Self::Folder => win.tr(
                "Drop files here or create a new folder",
                "Перетягніть сюди файли або створіть папку",
            ),
            Self::Hidden => win.tr(
                "Turn on hidden items to see them",
                "Увімкніть показ прихованих об’єктів, щоб побачити їх",
            ),
            Self::Unavailable => win.tr(
                "Check that the drive is connected, or change the path",
                "Перевірте, чи під’єднано диск, або змініть адресу",
            ),
            Self::Partial => win.tr(
                "Refresh the folder or check your access to it",
                "Оновіть папку або перевірте доступ до неї",
            ),
            Self::Home => win.tr(
                "Right-click a folder and choose Pin folder",
                "Клацніть папку правою кнопкою й виберіть «Закріпити в бічній панелі»",
            ),
            Self::Favorites => win.tr(
                "Right-click a file or folder and choose Add to Favorites",
                "Клацніть файл або папку правою кнопкою й виберіть «Додати до обраного»",
            ),
            Self::Label => win.tr(
                "Right-click a file and choose a label",
                "Клацніть файл правою кнопкою й виберіть мітку",
            ),
            Self::Filter | Self::Search(_) | Self::Unread(_) => "",
        }
    }
}

impl Pane {
    /// Something other than the files of Windows that nobody asked to see.
    pub(super) fn has_items(&self) -> bool {
        let mut entries = self.location.listing.entries.iter();
        entries.any(|e| self.system || !e.system)
    }
}

impl Files {
    /// Nothing is in the folder, also while it is read again. Such a page has
    /// no columns, and there is nothing to tell in the details.
    pub(super) fn bare(&self) -> bool {
        let p = self.pane();
        let listing = &p.location.listing;
        p.loaded
            && !p.unavailable
            && !p.is_page()
            && !p.filtered()
            && !p.depth.active()
            && listing.skipped == 0
            && !p.has_items()
    }

    pub(super) fn empty_state(&self, win: &Window) -> Option<Empty> {
        let p = self.pane();
        if self.preview.is_some() || p.pending.is_some() || p.depth.waiting() || p.view.len() != 0 {
            return None;
        }
        if let Some(text) = self.page_status(win).filter(|_| p.is_page()) {
            return if p.label_page().is_some() {
                Some(Empty::Search(text))
            } else {
                // Reading the lists takes a moment. The status line tells it.
                (!self.saved.busy()).then_some(Empty::Unread(text))
            };
        }
        if !p.loaded || p.unavailable {
            // A failed checked open must not be retried as an unchecked read.
            return (p.unavailable || !p.message.is_empty()).then_some(Empty::Unavailable);
        }
        if p.filtered() {
            return Some(Empty::Filter);
        }
        if let Some(page) = p.location.page() {
            return Some(match page {
                CollectionPage::Home => Empty::Home,
                CollectionPage::Favorites => Empty::Favorites,
                CollectionPage::Label(_) => Empty::Label,
            });
        }
        Some(if p.location.listing.skipped != 0 {
            Empty::Partial
        } else if p.has_items() {
            Empty::Hidden
        } else {
            Empty::Folder
        })
    }

    /// What was looked for and where, in one sentence.
    fn missed(&self, win: &Window) -> String {
        let pane = self.pane();
        let name = pane.shown_name(win, &self.places);
        let name = short(&name, 40);
        let nested = pane.depth.active();
        let text = Some(pane.filter.trim()).filter(|text| !text.is_empty());
        let text = text.map(|text| short(text, 24));
        let kind = (pane.kind != KindFilter::All).then(|| Self::kind_label(win, pane.kind));
        let label = pane.label.map(|label| labels::name(label, win.uk()));
        if win.uk() {
            let place = match (pane.is_page(), nested) {
                (true, _) => format!("на сторінці «{name}»"),
                (_, true) => format!("у папці «{name}» та її підпапках"),
                _ => format!("у папці «{name}»"),
            };
            match (text, kind, label) {
                (Some(text), None, None) => format!("Немає назв із «{text}» {place}"),
                (None, Some(kind), None) => format!("Немає об’єктів типу «{kind}» {place}"),
                (None, None, Some(label)) => format!("Немає файлів із міткою «{label}» {place}"),
                _ => format!("Ніщо {place} не відповідає всім умовам фільтра"),
            }
        } else {
            let place = match (pane.is_page(), nested) {
                (true, _) => format!("on the page “{name}”"),
                (_, true) => format!("in the folder “{name}” and its subfolders"),
                _ => format!("in the folder “{name}”"),
            };
            match (text, kind, label) {
                (Some(text), None, None) => format!("No names with “{text}” {place}"),
                (None, Some(kind), None) => format!("No items of the type “{kind}” {place}"),
                (None, None, Some(label)) => format!("No files with the label “{label}” {place}"),
                _ => format!("Nothing {place} matches every part of the filter"),
            }
        }
    }

    pub(super) fn layout_empty(&self, win: &Window, bounds: Option<[i32; 4]>) {
        let state = bounds.and_then(|_| self.empty_state(win));
        let mut buttons = state.map_or_else(Vec::new, |s| s.buttons(win, self.pane()));
        let width = |b: &(u16, &str, &str)| controls::command_width(b.2, true);
        let mut widths: Vec<_> = buttons.iter().map(width).collect();
        let lines = bounds.map_or(Some(0), |[_, _, w, h]| rows(&widths, w, h));
        let lines = lines.unwrap_or_else(|| {
            // Subfolders can also be searched from the menu of the type.
            buttons.remove(0);
            widths.remove(0);
            1
        });
        let focused = win.focused();
        let ids = (EMPTY_SEARCH..=EMPTY_RETRY).chain([EMPTY_CREATE]);
        let gone = ids.filter(|id| buttons.iter().all(|b| b.0 != *id));
        let mut lost = false;
        for id in gone {
            lost |= id == focused;
            win.hide(id);
        }
        if lost {
            win.focus(self.content_focus());
        }
        let (Some(state), Some(area)) = (state, bounds) else {
            win.hide(EMPTY_TITLE);
            win.hide(EMPTY_NOTE);
            return;
        };
        let pane = self.pane();
        let note: Cow<str> = match state {
            Empty::Filter => self.missed(win).into(),
            _ => state.hint(win).into(),
        };
        let partial = pane.current_listing().skipped > 0
            || matches!(&pane.depth, search::Depth::Results(tree) if tree.limited);
        let heading = if state == Empty::Filter && partial {
            win.tr(
                "No matches in scanned items",
                "Серед перевірених збігів немає",
            )
        } else {
            state.title(win)
        };
        let mut y = notice_with(win, area, state.mark(), [heading, &note], lines);
        let [left, _, w, _] = area;
        let count = widths.len() as i32;
        let all = widths.iter().sum::<i32>() + (count - 1) * size::FRAMES;
        let mut x = left + (w - all) / 2;
        for (n, ((id, mark, name), width)) in buttons.into_iter().zip(widths).enumerate() {
            win.tool(id, Face::Tool, mark, name, n == 0);
            if lines > 1 {
                win.place(id, left + (w - width) / 2, y, width, size::BUTTON);
                y += size::BUTTON + size::FRAMES;
            } else {
                win.place(id, x, y, width, size::BUTTON);
                x += width + size::FRAMES;
            }
        }
    }

    pub(super) fn empty_action(&mut self, win: &Window, id: u16) {
        if !win.tab_stop(id)
            || self.filter_pending
            || self.handoff.is_some()
            || self
                .empty_state(win)
                .is_none_or(|state| state.buttons(win, self.pane()).iter().all(|b| b.0 != id))
        {
            return;
        }
        match id {
            EMPTY_SEARCH => {
                win.focus(self.content_focus());
                self.toggle_search(win);
            }
            EMPTY_PICK => self.pick_favorite(win),
            EMPTY_CLEAR => self.clear_filter(win),
            EMPTY_ADDRESS => self.edit_field(win, ADDRESS),
            EMPTY_CREATE => self.change_files(win, operations::NEW_FOLDER),
            EMPTY_HIDDEN | EMPTY_RETRY => {
                win.focus(self.content_focus());
                if id == EMPTY_HIDDEN {
                    self.hidden_items(win);
                } else {
                    self.action(win, REFRESH);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_buttons_stand_beside_each_other_only_where_they_fit() {
        let widths = [182, 158];
        let beside = 182 + size::FRAMES + 158 + 24;
        assert_eq!(rows(&widths, beside, 112), Some(1));
        assert_eq!(rows(&widths, beside - 1, 400), Some(2));
        // A low pane keeps only the button that clears the filter.
        assert_eq!(rows(&widths, beside - 1, 180), None);
        assert_eq!(rows(&widths[1..], 100, 112), Some(1));
        assert_eq!(rows(&[], 100, 112), Some(0));
        // The smallest pane holds a long sentence and one button.
        assert!(height(LOW_HEAD, 2, 1) <= 112);
        assert_eq!(height(HEAD, 1, 0), 93);
        assert_eq!(height(HEAD, 1, 2) - height(HEAD, 1, 1), 40);
    }

    #[test]
    fn a_long_name_leaves_room_for_the_sentence() {
        assert_eq!(short("Renders", 40), "Renders");
        assert_eq!(short("Папка", 5), "Папка");
        assert_eq!(short("Довга папка", 7), "Довга…");
    }
}
