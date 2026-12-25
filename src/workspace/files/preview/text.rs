//! Text in the preview: a card with numbered lines and what is known about
//! them. Nothing in the text is run or loaded.
use super::*;
use crate::workspace::{
    controls::{
        picture::{Fact, Facts, Version},
        reader::{self, Look},
    },
    window::Menu,
};
use new_win::files::{Encoding, Text};
use windows::Win32::Foundation::POINT;

pub(in crate::workspace::files) struct Sheet {
    item: Item,
    version: Version,
    content: Text,
}

impl Sheet {
    pub(super) fn read(
        item: Option<Item>,
        read: impl FnOnce() -> io::Result<Text>,
    ) -> io::Result<Self> {
        let item = item.ok_or(io::ErrorKind::Unsupported)?;
        let meta = item.metadata().map_err(|_| io::ErrorKind::InvalidData)?;
        Ok(Self {
            version: (meta.len(), meta.modified().ok()),
            content: read()?,
            item,
        })
    }
}

/// A file whose first part is read for the details without a question.
pub(super) fn known(path: &Path) -> bool {
    let plain =
        |e: &std::ffi::OsStr| e.eq_ignore_ascii_case("txt") || e.eq_ignore_ascii_case("log");
    path.extension().is_some_and(plain) || format(path)[0] != "Plain text"
}

fn format(path: &Path) -> [String; 2] {
    let extension = path.extension().unwrap_or_default().to_string_lossy();
    let name = match extension.to_lowercase().as_str() {
        "md" | "markdown" => "Markdown",
        "json" => "JSON",
        "xml" => "XML",
        "html" | "htm" => "HTML",
        "css" => "CSS",
        "csv" => "CSV",
        "yaml" | "yml" => "YAML",
        "toml" => "TOML",
        "ini" => "INI",
        "js" => "JavaScript",
        "ts" => "TypeScript",
        "py" => "Python",
        "rs" => "Rust",
        "ps1" => "PowerShell",
        "sql" => "SQL",
        _ => return ["Plain text".into(), "Звичайний текст".into()],
    };
    [name.into(), name.into()]
}

fn endings(text: &str) -> Option<[String; 2]> {
    let both = text.matches("\r\n").count();
    let line = text.matches('\n').count() - both;
    let back = text.matches('\r').count() - both;
    let name = match (both > 0, line > 0, back > 0) {
        (false, false, false) => return None,
        (true, false, false) => "CRLF (Windows)",
        (false, true, false) => "LF (Unix)",
        (false, false, true) => "CR",
        _ => return Some(["Mixed".into(), "Змішані".into()]),
    };
    Some([name.into(), name.into()])
}

/// "12 345", as both languages write long numbers here.
fn number(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (n, digit) in digits.chars().enumerate() {
        if n > 0 && (digits.len() - n).is_multiple_of(3) {
            out.push('\u{a0}');
        }
        out.push(digit);
    }
    out
}

pub(super) fn facts(content: &Text, chosen: bool) -> Facts {
    let encoding = content.encoding.name();
    let encoding = if chosen {
        [
            format!("{encoding} (chosen)"),
            format!("{encoding} (вибрано)"),
        ]
    } else if content.guessed.is_some() {
        [
            format!("{encoding} (guess)"),
            format!("{encoding} (здогад)"),
        ]
    } else {
        [encoding.into(), encoding.into()]
    };
    let mut rows = Vec::new();
    let text = &content.text;
    if content.more {
        let part = ["First 64 KB".into(), "Перші 64 КБ".into()];
        rows.push(Fact(("Shown", "Показано"), part));
    } else if !text.is_empty() {
        let letters = text.chars().filter(|c| !matches!(c, '\r' | '\n')).count();
        for (name, count) in [
            (("Lines", "Рядків"), text.lines().count()),
            (("Words", "Слів"), text.split_whitespace().count()),
            (("Characters", "Символів"), letters),
        ] {
            rows.push(Fact::plain(name, number(count)));
        }
    }
    rows.push(Fact(("Encoding", "Кодування"), encoding.clone()));
    if let Some(endings) = endings(text) {
        rows.push(Fact(("Line endings", "Кінці рядків"), endings));
    }
    Facts {
        brief: Fact(("Encoding", "Кодування"), encoding),
        rows,
        text: !text.is_empty(),
    }
}

fn look(path: &Path) -> Look {
    if format(path)[0] == "Markdown" {
        Look::Markdown
    } else {
        Look::Lines
    }
}

impl Files {
    pub(in crate::workspace::files) fn show_text(
        &mut self,
        win: &Window,
        token: Token,
        data: io::Result<Sheet>,
    ) {
        if !self.finish_preview_job(win, &token) {
            return;
        }
        let Some(sheet) = data
            .ok()
            .filter(|sheet| self.preview_item().as_ref() == Some(&sheet.item))
        else {
            let why = (
                "Text unavailable. If the file changed, refresh the list with F5.",
                "Текст недоступний. Якщо файл змінився, оновіть список клавішею F5.",
            );
            return self.refuse(win, why);
        };
        let Sheet {
            item,
            version,
            content,
        } = sheet;
        let path = item.path();
        reader::show(win.child(PREVIEW), &content.text, look(path));
        let facts = facts(&content, false);
        let focus = win.focused() == PICTURE;
        self.open_card(win, item, None, facts, version, None);
        let Some(Preview::Picture(s)) = &mut self.preview else {
            return;
        };
        if content.text.is_empty() {
            let empty = ("The file is empty.", "Файл порожній.");
            s.canvas.notice.set(Some(empty));
        }
        s.text = Some(content);
        self.layout(win);
        if focus && win.tab_stop(PREVIEW) {
            win.focus(PREVIEW);
        }
    }

    /// Without a mark in the file its encoding is only a guess.
    pub(super) fn encoding_menu(&mut self, win: &Window) {
        let Some(Preview::Picture(s)) = &self.preview else {
            return;
        };
        let Some(content) = s.text.as_ref().filter(|text| text.guessed.is_some()) else {
            return;
        };
        let mut menu = Menu::default();
        menu.title(win.tr("Read the text as", "Прочитати текст як"));
        for (n, encoding) in Encoding::GUESSES.into_iter().enumerate() {
            let checked = encoding == content.encoding;
            menu.option(n as u16 + 1, encoding.name(), checked, true);
        }
        if let Ok(chosen @ 1..) = menu.show(win, PIC_CODE)
            && let Some(&encoding) = Encoding::GUESSES.get(usize::from(chosen - 1))
        {
            self.read_as(win, encoding);
        }
    }

    /// Only the view changes, never the file.
    pub(in crate::workspace::files) fn read_as(&mut self, win: &Window, encoding: Encoding) {
        let Some(Preview::Picture(s)) = &mut self.preview else {
            return;
        };
        let Some(content) = &mut s.text else {
            return;
        };
        let read = content
            .guessed
            .as_ref()
            .and_then(|bytes| encoding.read(bytes).ok());
        let Some(text) = read else {
            let why = (
                "The text does not fit this encoding.",
                "Текст не відповідає цьому кодуванню.",
            );
            return s.tell(win, Some(why));
        };
        content.text = text;
        content.encoding = encoding;
        s.canvas.notice.set(None);
        s.canvas.describe(facts(content, true));
        let path = s.canvas.path();
        reader::show(win.child(PREVIEW), &content.text, look(path));
        self.layout(win);
        self.find_text(win);
        win.repaint(PICTURE);
    }

    /// Whether a piece of the text is chosen, so the keys to copy belong to it.
    pub(in crate::workspace::files) fn text_chosen(&self, win: &Window) -> bool {
        let Some(Preview::Picture(s)) = &self.preview else {
            return false;
        };
        s.canvas.text()
            && s.canvas.layout.get().image_visible()
            && !reader::selected(win.child(PREVIEW)).is_empty()
    }

    pub(in crate::workspace::files) fn look_at_field(&mut self, win: &Window, inside: bool) {
        if let Some(Preview::Picture(s)) = &self.preview
            && s.canvas.looking.replace(inside) != inside
        {
            win.repaint(PICTURE);
        }
    }

    /// Marks every place with the words of the field, from the one on show on.
    pub(in crate::workspace::files) fn find_text(&mut self, win: &Window) {
        let Some(Preview::Picture(s)) = &mut self.preview else {
            return;
        };
        if !s.canvas.text() {
            return;
        }
        let field = win.child(PREVIEW);
        let words = win.value(PIC_FIND);
        let from = s.found.get(s.current).map_or(0, |place| place.0);
        s.found = reader::find(field, &words);
        s.current = s.found.iter().position(|p| p.0 >= from).unwrap_or(0);
        reader::mark(field, &s.found);
        self.show_match(win);
    }

    fn show_match(&mut self, win: &Window) {
        let Some(Preview::Picture(s)) = &self.preview else {
            return;
        };
        let place = s.found.get(s.current).copied();
        reader::select(win.child(PREVIEW), place);
        let number = place.map_or(0, |_| s.current + 1);
        let some = !win.value(PIC_FIND).is_empty();
        s.canvas
            .matches
            .set(some.then_some((number, s.found.len())));
        s.layout_tools(win, s.canvas.layout.get());
        win.repaint(PICTURE);
    }

    /// The last match is followed by the first one.
    pub(super) fn next_match(&mut self, win: &Window, forward: bool) {
        let Some(Preview::Picture(s)) = &mut self.preview else {
            return;
        };
        let count = s.found.len();
        if count > 0 {
            s.current = (s.current + if forward { 1 } else { count - 1 }) % count;
            self.show_match(win);
        }
    }

    /// Keys of the field, and those that lead to it from the text.
    pub(super) fn search_key(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        id: u16,
        mods: Modifiers,
    ) -> Option<bool> {
        let Some(Preview::Picture(s)) = &self.preview else {
            return None;
        };
        if !s.canvas.text() || !s.canvas.layout.get().image_visible() {
            return None;
        }
        let inside = id == PIC_FIND;
        match key {
            VK_F if mods.ctrl && !mods.shift => {
                win.focus(PIC_FIND);
                win.select_all(PIC_FIND);
            }
            VK_F3 if !mods.ctrl => self.next_match(win, !mods.shift),
            VK_RETURN if inside => self.next_match(win, !mods.shift),
            VK_ESCAPE if inside && !win.value(PIC_FIND).is_empty() => {
                win.text(PIC_FIND, "");
                self.find_text(win);
            }
            VK_DOWN if inside => win.focus(PREVIEW),
            // The preview closes, and the focus moves on.
            VK_ESCAPE | VK_TAB => return None,
            _ if inside => return Some(false),
            _ => return None,
        }
        Some(true)
    }

    pub(in crate::workspace::files) fn text_menu(
        &mut self,
        win: &Window,
        point: Option<POINT>,
    ) -> Result<()> {
        const COPY: u16 = 1;
        const ALL: u16 = 2;
        let field = win.child(PREVIEW);
        let mut menu = Menu::default();
        let some = !reader::selected(field).is_empty();
        let copy = win.tr("Copy\tCtrl+C", "Копіювати\tCtrl+C");
        menu.option(COPY, copy, false, some).mark("\u{e8c8}");
        menu.action(ALL, win.tr("Select all\tCtrl+A", "Виділити все\tCtrl+A"));
        let chosen = match point {
            Some(point) => menu.at(win, point)?,
            None => menu.show(win, PREVIEW)?,
        };
        match chosen {
            COPY => reader::copy(field),
            ALL => win.select_all(PREVIEW),
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_numbers_are_split_into_groups() {
        for (value, text) in [
            (0, "0"),
            (999, "999"),
            (1234, "1 234"),
            (1234567, "1 234 567"),
        ] {
            assert_eq!(number(value).replace('\u{a0}', " "), text);
        }
    }

    #[test]
    fn the_ends_of_lines_are_named_only_when_there_are_some() {
        for (text, name) in [
            ("one", None),
            ("a\r\nb\r\n", Some("CRLF (Windows)")),
            ("a\nb", Some("LF (Unix)")),
            ("a\rb", Some("CR")),
            ("a\r\nb\n", Some("Mixed")),
        ] {
            let found = endings(text).map(|names| names[0].clone());
            assert_eq!(found.as_deref(), name, "{text:?}");
        }
    }
}
