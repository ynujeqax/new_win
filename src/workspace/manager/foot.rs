//! The two lines of words around a page: what the page shows below its title,
//! and at the foot what the numbers cover, with a link to a related page.
use super::{
    sections::{LAST, Section, Section::*},
    settings::{BELOW, LINK, RETRY},
    *,
};
use crate::workspace::{
    chrome::Face,
    controls::{
        self, Button,
        sheet::{
            Sheet,
            foot::{Foot, PART},
        },
    },
};

use new_win::native::shell;

/// Where a link stands: a button covers what is behind it, so it keeps clear of
/// the round corner of the page.
pub(super) const CORNER: i32 = 5;
pub(super) const ABOVE: i32 = 41;
pub(super) const HIGH: i32 = 26;
/// Its mark of 14 pixels, and 12 pixels at both ends.
pub(super) const ROUND: i32 = 45;
/// Two links are 36 pixels apart, and their own ends make 26 of them.
const BETWEEN: i32 = 10;

/// A mark and the words after it.
pub(super) type Note<'a> = (&'static str, &'a str);

pub(super) fn create(win: &mut Window) -> Result<()> {
    for id in [SUMMARY, DETAIL] {
        win.canvas(id)?;
        // Only words, no command.
        win.enable(id, false);
    }
    about(win, "");
    show(win, false, &[], None);
    Ok(())
}

/// `live` puts the green dot before the first part. The end gives way to the
/// other parts in a narrow window.
pub(super) fn show(win: &Window, live: bool, parts: &[&str], end: Option<Note>) {
    let words = parts.iter().copied().chain(end.map(|(_, words)| words));
    let text = words.collect::<Vec<_>>().join(PART);
    let foot = Foot {
        live,
        end: end.map(|(mark, _)| mark),
    };
    draw(win, DETAIL, text, Sheet::Foot(foot));
}

/// What the page shows, below or beside its title.
pub(super) fn about(win: &Window, text: &str) {
    draw(win, SUMMARY, text.into(), Sheet::Note { end: None });
}

/// The remark below a table.
pub(super) fn remark(win: &Window, mark: &'static str, text: &str) {
    draw(win, BELOW, text.into(), Sheet::Remark(mark));
}

pub(super) fn draw(win: &Window, id: u16, label: String, sheet: Sheet) {
    let name = label.clone();
    let button = Button {
        label,
        sheet: Some(Rc::new(sheet)),
        ..Default::default()
    };
    win.draw_button(id, &name, button);
}

/// Says why some lines are missing.
pub(super) fn narrowed(win: &Window, query: &str) {
    let (state, query) = if win.uk() {
        ("Відфільтровано", format!("Пошук «{query}»"))
    } else {
        ("Filtered", format!("Search for “{query}”"))
    };
    show(win, true, &[state, &query], None);
}

/// One plain message, such as a failure.
pub(super) fn say(win: &Window, text: &str) {
    show(win, false, &[text], None);
}

/// The width of the name of a button in the units of the layout.
pub(super) fn name_width(win: &Window, name: &str) -> i32 {
    let dpi = win.dpi().max(1) as i32;
    // The parts around the name are rounded one by one, which may take a pixel.
    let parts = i32::from(dpi % 96 > 0);
    // Without the own font every letter takes about this much.
    controls::small_width(name).map_or(8 * name.chars().count() as i32, |w| {
        (w * 96 + dpi - 1) / dpi + parts
    })
}

/// Between the frames of two commands at the top of a page, and from a frame to
/// the line between two of them.
pub(super) const APART: i32 = crate::theme::size::FRAMES;

/// A command is as wide as its words with the mark before them.
pub(super) fn command_width(win: &Window, name: &str, mark: bool) -> i32 {
    name_width(win, name) + if mark { 55 } else { 32 }
}

impl Section {
    /// The page that says more. None is the page of Windows for accounts.
    fn related(self) -> Option<(&'static str, (&'static str, &'static str), Option<Section>)> {
        Some(match self {
            Performance => (
                "\u{e9e9}",
                ("History settings", "Параметри історії"),
                Some(Settings),
            ),
            History => (
                "\u{e81c}",
                ("Performance history", "Історія продуктивності"),
                Some(Performance),
            ),
            Users => (
                "\u{e8a7}",
                ("Windows accounts", "Облікові записи Windows"),
                None,
            ),
            Hardware => (
                "\u{e946}",
                ("System info", "Відомості про систему"),
                Some(System),
            ),
            Startup | Details | Services | Network | Storage | Sensors | System | Tweaks
            | Settings => {
                return None;
            }
        })
    }
}

impl Manager {
    /// Whether the numbers follow the computer, and the word for it.
    pub(super) fn pulse(&self, win: &Window) -> (bool, String) {
        let paused = self.frozen(win);
        if paused.is_empty() {
            (true, win.tr("Live", "Наживо").into())
        } else {
            (false, paused)
        }
    }

    /// The link of the open page with its name.
    fn link(&self, win: &Window) -> Option<Note<'static>> {
        let properties = ("\u{e8a0}", win.tr("Properties", "Властивості"));
        match self.sections.shown? {
            Details => self.chosen_process().map(|_| properties),
            Services => self.service_runs().then_some(properties),
            Settings => Some((
                "\u{e896}",
                win.tr("Check for updates", "Перевірити оновлення"),
            )),
            section => section
                .related()
                .map(|(mark, (en, uk), _)| (mark, win.tr(en, uk))),
        }
    }

    pub(super) fn follow_link(&mut self, win: &Window) {
        match self.sections.shown {
            Some(Details) => self.open_properties(win),
            Some(Services) => self.open_host(win),
            Some(Settings) => self.ask_release(win),
            Some(section) => match section.related() {
                Some((.., Some(target))) => {
                    if section == History {
                        // The graphs show the time that the programs had here.
                        self.show_period(win, Some(self.history.span()));
                    }
                    self.open_section(win, target);
                }
                Some((.., None)) if !shell::open_page(shell::Page::Accounts) => win.error(win.tr(
                    "Windows did not open its accounts.",
                    "Windows не відкрила облікові записи.",
                )),
                _ => {}
            },
            None => {}
        }
    }

    /// The words, the button after a failure and the link, which ends at `end`.
    pub(super) fn layout_foot(&self, win: &Window, end: i32) {
        let a = win.area(640);
        let left = a.x + 22;
        let mut right = end - CORNER;
        let mut link = |id, mark, name: &str| {
            let width = name_width(win, name) + ROUND;
            // The words need some room too.
            if right - width - left < 200 {
                return win.hide(id);
            }
            win.tool(id, Face::Link, mark, name, false);
            win.place(id, right - width, a.h - ABOVE, width, HIGH);
            right -= width + BETWEEN;
        };
        match self.link(win) {
            Some((mark, name)) => link(LINK, mark, name),
            None => win.hide(LINK),
        }
        if self.retry_offered() {
            link(RETRY, "\u{e72c}", win.tr("Retry", "Повторити"));
        } else {
            win.hide(RETRY);
        }
        // Words without a link end above the ends of the other links.
        let right = right - if right == end - CORNER { 11 } else { 0 };
        win.place(DETAIL, left, a.h - ABOVE, right - left, HIGH);
    }

    /// The link of Details and of Services leads to the chosen process.
    pub(super) fn show_link(&self, win: &Window) {
        let name = self.link(win).map(|(_, name)| name);
        let shown = win.placed(LINK).map(|_| win.value(LINK));
        if name != shown.as_deref() {
            // Keyboard focus must not stay on a link that just went away.
            if name.is_none() && win.focused() == LINK {
                win.focus(self.sections.shown.unwrap_or(Details).list());
            }
            self.layout_foot(win, win.area(640).w - 10);
        }
    }
}

const _: () = assert!(LINK <= LAST && RETRY <= LAST);
