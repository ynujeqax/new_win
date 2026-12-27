//! Text in the preview: a card with numbered lines and what is known about
//! them. Nothing in the text is run or loaded.
use super::*;
use crate::workspace::{
    controls::{
        picture::{Fact, Facts, Version, counted},
        reader::{self, Language, Look},
    },
    window::Menu,
};
use new_win::{
    files::{self, Encoding, NotText, Text},
    native::archive::{self, Fault},
};
use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::WM_KEYDOWN};

pub(in crate::workspace::files) struct Sheet {
    item: Item,
    version: Version,
    content: Text,
    /// Only for an archive, together with the reason why no names are there.
    facts: Option<Facts>,
    empty: Option<(&'static str, &'static str)>,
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
            facts: None,
            empty: None,
        })
    }

    /// The names in an archive. Those of a big one can lie between the
    /// contents, so they are looked for only as long as in the details.
    pub(super) fn names(item: Option<Item>, uk: bool, stop: impl Fn() -> bool) -> io::Result<Self> {
        let (mut own, mut empty) = (None, None);
        let names = item.clone();
        let mut sheet = Self::read(item, || {
            let item = names.ok_or(io::ErrorKind::Unsupported)?;
            let (text, more, rows) = match local::archive_names(&item, about::NAMES, || !stop())? {
                Ok(list) if list.entries.is_empty() && !list.whole => {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                Ok(list) => {
                    empty = Some(("The archive is empty.", "Архів порожній."));
                    let (text, more) = names_of(&list.entries, uk);
                    (text, more, about::counted(&list.summary(|_| true)))
                }
                Err(Fault::Password | Fault::Locked) => {
                    empty = Some((
                        "The names are protected. Open the archive to enter the password.",
                        "Назви захищено. Відкрийте архів, щоб ввести пароль.",
                    ));
                    (String::new(), false, vec![about::protection()])
                }
                Err(_) => {
                    empty = Some((
                        "The archive is damaged, or Windows cannot read it.",
                        "Архів пошкоджено, або Windows не вміє його читати.",
                    ));
                    let state = ["Not readable".into(), "Не читається".into()];
                    let rows = vec![Fact(("State", "Стан"), state)];
                    (String::new(), false, rows)
                }
            };
            own = Some(Facts {
                brief: Fact(rows[0].0, rows[0].1.clone()),
                text: !text.is_empty(),
                rows: rows.into_iter().chain(more.then(beginning)).collect(),
            });
            Ok(Text {
                text,
                encoding: None,
                more,
                guessed: None,
            })
        })?;
        (sheet.facts, sheet.empty) = (own, empty);
        Ok(sheet)
    }
}

/// A line for every file, its size before its name. A folder is named only
/// when nothing else tells of it. Also whether not all of them are here.
fn names_of(entries: &[archive::Entry], uk: bool) -> (String, bool) {
    let mut names: Vec<_> = entries
        .iter()
        .filter_map(|entry| {
            let mut name = archive::parts(&entry.name).collect::<Vec<_>>().join("\\");
            if name.is_empty() {
                return None;
            }
            if entry.kind == archive::Kind::Folder {
                name.push('\\');
            }
            Some((name.to_lowercase(), name, entry))
        })
        .collect();
    names.sort_by(|a, b| a.0.cmp(&b.0));
    let mut text = String::new();
    for (n, (key, name, entry)) in names.iter().enumerate() {
        let folder = entry.kind == archive::Kind::Folder;
        let next = names.get(n + 1);
        if folder && next.is_some_and(|next| next.0.starts_with(key)) {
            continue;
        }
        let size = match entry.size {
            _ if folder => String::new(),
            Some(size) => bytes(size, uk),
            None => "—".into(),
        };
        let name = name.replace(char::is_control, " ");
        let line = format!("{size:>10}\t{name}");
        if text.len() + line.len() >= files::PREVIEW {
            return (text, true);
        }
        if !text.is_empty() {
            text.push('\n');
        }
        text += &line;
    }
    (text, false)
}

fn beginning() -> Fact {
    let part = ["The beginning".into(), "Початок".into()];
    Fact(("Shown", "Показано"), part)
}

/// A file whose first part is read for the details without a question.
pub(super) fn known(path: &Path) -> bool {
    let plain =
        |e: &std::ffi::OsStr| e.eq_ignore_ascii_case("txt") || e.eq_ignore_ascii_case("log");
    path.extension().is_some_and(plain)
        || local::contents::is_document(path)
        || format(path)[0] != "Plain text"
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

/// Nobody asks how the words of a document are written.
fn words(content: &Text) -> Facts {
    let text = &content.text;
    let brief = if content.more {
        beginning()
    } else {
        Fact::plain(
            ("Words", "Слів"),
            counted(text.split_whitespace().count() as u64),
        )
    };
    let mut rows = vec![Fact(brief.0, brief.1.clone())];
    if !content.more {
        let letters = text.chars().filter(|c| !c.is_control()).count();
        rows.push(Fact::plain(
            ("Characters", "Символів"),
            counted(letters as u64),
        ));
    }
    Facts {
        brief,
        rows,
        text: !text.is_empty(),
    }
}

pub(super) fn facts(content: &Text, chosen: bool) -> Facts {
    let Some(encoding) = content.encoding else {
        return words(content);
    };
    let encoding = encoding.name();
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
            rows.push(Fact::plain(name, counted(count as u64)));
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

/// `source` is the wish to see a page as it is written.
fn look(path: &Path, source: bool) -> Look {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if local::contents::is_table(path) || archive::stem(&name).is_some() {
        Look::Table
    } else if local::contents::is_document(path) {
        Look::Prose
    } else if is_page(path) {
        if source { Look::Markdown } else { Look::Page }
    } else {
        let extension = path.extension().unwrap_or_default();
        Language::of(&extension.to_string_lossy()).map_or(Look::Lines, Look::Code)
    }
}

/// A text that is read as a page.
pub(super) fn is_page(path: &Path) -> bool {
    format(path)[0] == "Markdown"
}

/// The words of a link, where `%20` stands for a space.
fn decoded(link: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(link.len());
    let mut rest = link.as_bytes();
    while let [first, after @ ..] = rest {
        rest = after;
        let hex = |b: u8| char::from(b).to_digit(16);
        let sign = match after {
            [a, b, ..] if *first == b'%' => hex(*a).zip(hex(*b)),
            _ => None,
        };
        bytes.push(match sign {
            Some((a, b)) => {
                rest = &after[2..];
                (a * 16 + b) as u8
            }
            None => *first,
        });
    }
    String::from_utf8(bytes).ok()
}

/// The place that a link inside of a file leads to, seen from its folder.
/// Another disk or computer is never asked because of a click in a text.
fn beside(folder: &Path, link: &str) -> Option<PathBuf> {
    let link = link.split(['#', '?']).next().unwrap_or_default();
    let name = decoded(link)?.replace('/', "\\");
    let bad = |c: char| c.is_control() || "<>:\"|?*".contains(c);
    if name.is_empty() || name.starts_with('\\') || name.contains(bad) {
        return None;
    }
    let mut place = folder.to_owned();
    for part in name.split('\\') {
        match part {
            "" | "." => {}
            ".." => {
                if !place.pop() {
                    return None;
                }
            }
            name => place.push(name),
        }
    }
    (place != folder).then_some(place)
}

impl Files {
    /// Another look at the same Markdown file, and at those after it.
    pub(super) fn toggle_source(&mut self, win: &Window) {
        self.source = !self.source;
        win.turn_softly();
        self.show_content(win);
    }

    fn show_content(&mut self, win: &Window) {
        let Some(Preview::Picture(s)) = &mut self.preview else {
            return;
        };
        s.source = is_page(s.canvas.path()).then_some(self.source);
        let Some(content) = &s.text else {
            return;
        };
        let look = look(s.canvas.path(), self.source);
        reader::show(win.child(PREVIEW), &content.text, look);
        self.layout(win);
        self.find_text(win);
        win.repaint(PICTURE);
    }

    /// A web page opens in the browser, a heading comes into sight, and a file
    /// is shown in its folder. Anything else does nothing.
    pub(in crate::workspace::files) fn follow_link(&mut self, win: &Window, link: &str) {
        if let Some(name) = link.strip_prefix('#') {
            let name = decoded(name).unwrap_or_default();
            return reader::go_to(win.child(PREVIEW), &name);
        }
        if link.contains("://") {
            if let Some(site) = new_win::start::web::Site::parse(link) {
                self.submit_open(win, move || {
                    // Tests never start a program.
                    if cfg!(test) {
                        return Ok(());
                    }
                    shell::open_uri(site.url()).map_err(io::Error::other)
                });
            }
            return;
        }
        let Some(Preview::Picture(s)) = &self.preview else {
            return;
        };
        let folder = s.canvas.path().parent();
        if let Some(place) = folder.and_then(|folder| beside(folder, link)) {
            self.show_place(win, &place);
        }
    }

    pub(in crate::workspace::files) fn show_text(
        &mut self,
        win: &Window,
        token: Token,
        data: io::Result<Sheet>,
    ) {
        if !self.finish_preview_job(win, &token) {
            return;
        }
        let own = |e: &io::Error| e.get_ref().is_some_and(|e| e.is::<NotText>());
        let foreign = data.as_ref().is_err_and(own);
        let Some(sheet) = data
            .ok()
            .filter(|sheet| self.preview_item().as_ref() == Some(&sheet.item))
        else {
            let why = if foreign {
                (
                    "This is not a text file, so its contents cannot be shown here.",
                    "Це не текстовий файл, тому показати його вміст тут не можна.",
                )
            } else {
                (
                    "Text unavailable. If the file changed, refresh the list with F5.",
                    "Текст недоступний. Якщо файл змінився, оновіть список клавішею F5.",
                )
            };
            return self.refuse(win, why);
        };
        let Sheet {
            item,
            version,
            content,
            facts: own,
            empty,
        } = sheet;
        let path = item.path();
        let look = look(path, self.source);
        let source = is_page(path).then_some(self.source);
        reader::show(win.child(PREVIEW), &content.text, look);
        let facts = own.unwrap_or_else(|| facts(&content, false));
        let focus = win.focused() == PICTURE;
        self.open_card(win, item, None, facts, version, None);
        let Some(Preview::Picture(s)) = &mut self.preview else {
            return;
        };
        if content.text.is_empty() {
            let text = if content.encoding.is_some() {
                ("The file is empty.", "Файл порожній.")
            } else {
                ("This document has no text.", "У документі немає тексту.")
            };
            s.canvas.notice.set(empty.or(Some(text)));
        }
        s.text = Some(content);
        s.source = source;
        self.layout(win);
        if !win.value(PIC_FIND).is_empty() {
            self.find_text(win);
        }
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
            let checked = Some(encoding) == content.encoding;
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
        content.encoding = Some(encoding);
        s.canvas.notice.set(None);
        s.canvas.describe(facts(content, true));
        self.show_content(win);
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
        reader::mark(field, &s.found);
        // Without words a comparison goes from one difference to the next.
        if words.is_empty() && s.pair.is_some() {
            s.found = reader::places(field);
        }
        s.current = s.found.iter().position(|p| p.0 >= from).unwrap_or(0);
        self.show_match(win);
    }

    fn show_match(&mut self, win: &Window) {
        let Some(Preview::Picture(s)) = &self.preview else {
            return;
        };
        let place = s.found.get(s.current).copied();
        let words = !win.value(PIC_FIND).is_empty();
        match place.filter(|_| !words) {
            Some(place) => reader::bring(win.child(PREVIEW), place),
            None => reader::select(win.child(PREVIEW), place),
        }
        let number = place.map_or(0, |_| s.current + 1);
        let some = words || s.pair.is_some();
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
            // From every button of the card, as in a browser.
            VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT if mods.plain() && !inside && id != PREVIEW => {
                crate::workspace::controls::send(win.child(PREVIEW), WM_KEYDOWN, key.0.into(), 1);
            }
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
        const LINK: u16 = 3;
        let field = win.child(PREVIEW);
        let mut menu = Menu::default();
        let link = match point {
            Some(point) => reader::link_at(field, point).map(|link| link.1),
            None => reader::link_chosen(field),
        };
        if link.is_some() {
            menu.action(LINK, win.tr("Open link", "Відкрити посилання"))
                .mark("\u{e71b}");
        }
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
            LINK => self.follow_link(win, &link.unwrap_or_default()),
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_leads_only_to_the_same_disk() {
        let folder = Path::new(r"C:\a\b");
        for (link, place) in [
            ("c.md", Some(r"C:\a\b\c.md")),
            ("./c%20d/%D0%B6.md#e", Some(r"C:\a\b\c d\ж.md")),
            ("../c", Some(r"C:\a\c")),
            ("../../../c", None),
            ("//host/c", None),
            (r"\\host\c", None),
            ("%5C%5Chost/c", None),
            ("D:/c", None),
            ("c:d", None),
            ("mailto:a@b.c", None),
            ("a%00b", None),
            ("%FF", None),
            (".", None),
            ("#a", None),
        ] {
            assert_eq!(
                beside(folder, link).as_deref(),
                place.map(Path::new),
                "{link}"
            );
        }
    }

    #[test]
    fn long_numbers_are_split_into_groups() {
        for (value, text) in [
            (0, "0"),
            (999, "999"),
            (1234, "1 234"),
            (1234567, "1 234 567"),
        ] {
            assert_eq!(counted(value).replace('\u{a0}', " "), text);
        }
    }

    #[test]
    fn an_archive_is_shown_as_names_after_their_sizes() {
        use archive::Kind;
        let entry = |name: &str, kind, size| archive::Entry {
            name: name.into(),
            kind,
            size,
            modified: None,
            locked: false,
        };
        let all = [
            entry("b/В.txt", Kind::File, Some(1)),
            entry("b/а\n.txt", Kind::File, Some(2048)),
            entry("./", Kind::Folder, None),
            entry("b/", Kind::Folder, None),
            entry("a", Kind::Folder, None),
            entry("c.gz", Kind::File, None),
        ];
        let text = "\ta\\\n2 KB\tb\\а .txt\n1 B\tb\\В.txt\n—\tc.gz";
        let (found, more) = names_of(&all, false);
        let lines: Vec<_> = found.lines().map(str::trim_start).collect();
        assert_eq!(
            (lines.join("\n").as_str(), more),
            (text.trim_start(), false)
        );
        // Every size ends at the same place.
        assert!(
            found
                .lines()
                .all(|line| line.chars().position(|c| c == '\t') == Some(10))
        );
        let many: Vec<_> = (0..9000)
            .map(|n| entry(&format!("{n}.bin"), Kind::File, Some(n)))
            .collect();
        let (found, more) = names_of(&many, true);
        assert!(more && found.len() < files::PREVIEW && found.ends_with(".bin"));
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
