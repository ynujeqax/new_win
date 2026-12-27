//! Two files on the card of the quick look, the older one first: two pictures
//! with a line between them, or one text with only what differs.
use super::{text::facts, *};
use crate::workspace::controls::{
    picture::{COMPARE_MARK, Canvas, Fact, Facts, Known, Pair, Side, counted},
    reader::{self, Look},
};
use crate::workspace::window::Menu;
use local::image::Picture;
use new_win::{
    files::{Encoding, Entry, Text, difference},
    start::paths::Issue,
};
use std::time::SystemTime;

/// So much of a text is compared.
const MOST: usize = 1 << 20;
const COMPARING: Caption = ("Comparing…", "Порівнюю…");

/// One of the files, as its list knows it.
#[derive(Clone)]
pub(in crate::workspace::files) struct One {
    item: Item,
    bytes: u64,
    modified: Option<SystemTime>,
}

pub(in crate::workspace::files) enum Content {
    Pictures(Box<[Picture; 2]>),
    Text(difference::Compared),
    /// Nothing to look at, only words about both.
    Words(Caption),
}

pub(in crate::workspace::files) struct Both {
    sides: [Side; 2],
    outcome: Vec<Fact>,
    content: Content,
}

/// The name of each file. Two equal names stand after their folders.
fn names(paths: [&Path; 2]) -> [String; 2] {
    let last = |path: &Path| path.file_name().unwrap_or_default().display().to_string();
    let own = paths.map(last);
    if own[0].to_lowercase() != own[1].to_lowercase() {
        return own;
    }
    paths.map(|path| match path.parent().map(last) {
        Some(folder) if !folder.is_empty() => format!("{folder}\\{}", last(path)),
        _ => path.display().to_string(),
    })
}

fn side(name: String, bytes: u64, modified: Option<SystemTime>) -> Side {
    let mut facts = vec![Fact(
        ("Size", "Розмір"),
        [false, true].map(|uk| super::bytes(bytes, uk)),
    )];
    if let Some(at) = modified {
        let date = |uk| local::short_date(at, uk).unwrap_or_default();
        facts.push(Fact(("Modified", "Змінено"), [date(false), date(true)]));
    }
    Side { name, facts }
}

fn same_bytes(paths: [&Path; 2], bytes: u64, go: impl Fn() -> bool) -> io::Result<bool> {
    let equal = |ends| {
        let [one, other] = paths.map(|path| local::origin::digest(path, ends, &go));
        Ok::<_, io::Error>(one? == other?)
    };
    // The ends of a small file are all of it.
    Ok(equal(true)? && (bytes <= 2 * local::origin::END || equal(false)?))
}

fn percent(share: f64) -> [String; 2] {
    let percent = share * 100.;
    let number = match percent {
        0. => return ["None".into(), "Немає".into()],
        _ if percent < 0.1 => "< 0.1".into(),
        _ if percent < 10. => format!("{percent:.1}"),
        _ => format!("{percent:.0}"),
    };
    [format!("{number}%"), format!("{number}\u{a0}%")]
}

impl Both {
    pub(super) fn read(items: &[Item; 2], go: impl Fn() -> bool) -> io::Result<Self> {
        let metas = [items[0].metadata(), items[1].metadata()];
        let [one, other] = metas.map(|meta| meta.map_err(|_: Issue| io::ErrorKind::InvalidData));
        let metas = [one?, other?];
        let paths = [items[0].path(), items[1].path()];
        let [first, second] = names(paths);
        let known = |name, n: usize| side(name, metas[n].len(), metas[n].modified().ok());
        let mut both = Self {
            sides: [known(first, 0), known(second, 1)],
            outcome: Vec::new(),
            content: Content::Words((
                "The files differ. Their contents cannot be shown side by side.",
                "Файли різні. Показати їхній вміст поруч не можна.",
            )),
        };
        let bytes = metas[0].len();
        if bytes == metas[1].len() && same_bytes(paths, bytes, &go)? {
            both.content = Content::Words((
                "Both files are the same, byte for byte.",
                "Обидва файли однакові до останнього байта.",
            ));
            return Ok(both);
        }
        if paths.iter().all(|path| local::image::can_preview(path)) {
            let read = |item| local::image::picture_item(item, || !go());
            if let (Ok(one), Ok(other)) = (read(&items[0]), read(&items[1])) {
                both.pictures([one, other]);
            }
        } else if let (Ok(old), Ok(new)) = (
            local::text_item(&items[0], MOST),
            local::text_item(&items[1], MOST),
        ) {
            both.texts([old, new]);
        }
        if go() {
            Ok(both)
        } else {
            Err(io::ErrorKind::Interrupted.into())
        }
    }

    fn pictures(&mut self, pictures: [Picture; 2]) {
        for (side, picture) in self.sides.iter_mut().zip(&pictures) {
            let (w, h) = picture.bitmap.source;
            let size = Fact::plain(("Dimensions", "Розміри"), format!("{w} × {h} px"));
            side.facts.insert(0, size);
        }
        let name = ("Different pixels", "Різних пікселів");
        let share = pictures[0].differs(&pictures[1]);
        self.outcome = share
            .map(|share| Fact(name, percent(share)))
            .into_iter()
            .collect();
        self.content = Content::Pictures(Box::new(pictures));
    }

    fn texts(&mut self, texts: [Text; 2]) {
        let found = difference::compared(&texts[0].text, &texts[1].text);
        let plain = texts.iter().all(|text| text.encoding.is_some());
        for (side, text) in self.sides.iter_mut().zip(&texts) {
            // Lines, encoding and their ends, as for one file.
            let own = [
                ("Lines", "Рядків"),
                ("Encoding", "Кодування"),
                ("Line endings", "Кінці рядків"),
            ];
            let more = facts(text, false).rows.into_iter();
            side.facts.extend(more.filter(|fact| own.contains(&fact.0)));
        }
        let cut = texts.iter().any(|text| text.more);
        if cut {
            let part = ["First 1 MB".into(), "Перший 1 МБ".into()];
            self.outcome.push(Fact(("Compared", "Порівняно"), part));
        }
        if found.text.is_empty() {
            self.content = Content::Words(match (cut, plain) {
                (true, _) => (
                    "The files differ only after the part that was compared.",
                    "Файли відрізняються лише після порівняної частини.",
                ),
                (_, true) => (
                    "The text is the same. Only the encoding or the line endings differ.",
                    "Текст однаковий. Відрізняються лише кодування або кінці рядків.",
                ),
                _ => (
                    "The words are the same. The files differ in something else.",
                    "Слова однакові. Файли відрізняються чимось іншим.",
                ),
            });
            return;
        }
        for (name, count) in [
            (("Removed lines", "Зникло рядків"), found.gone),
            (("Added lines", "Додано рядків"), found.new),
        ] {
            self.outcome.push(Fact::plain(name, counted(count as u64)));
        }
        if found.more {
            let part = ["The beginning".into(), "Початок".into()];
            self.outcome.push(Fact(("Shown", "Показано"), part));
        }
        self.content = Content::Text(found);
    }
}

fn one(pane: &Pane, row: usize) -> Option<One> {
    let entry = pane.view.entry(row)?;
    if entry.folder || entry.link {
        return None;
    }
    let item = match pane.source(row)? {
        shell::operations::Source::Found(item) => item,
        shell::operations::Source::Listed(listed) => listed.item()?,
        shell::operations::Source::Named(_) => return None,
    };
    Some(One {
        item,
        bytes: entry.size.unwrap_or(0),
        modified: entry.modified,
    })
}

impl Files {
    /// Both chosen files of the list, the older one first.
    pub(in crate::workspace::files) fn chosen_pair(&self) -> Option<[One; 2]> {
        let pane = self.pane();
        let &[first, second] = &pane.selection.rows[..] else {
            return None;
        };
        if !pane.ready() || pane.is_page() {
            return None;
        }
        by_age([one(pane, first)?, one(pane, second)?])
    }

    /// The only chosen file here and the one in the next pane.
    pub(in crate::workspace::files) fn pair_across(&self) -> Option<[One; 2]> {
        let tab = self.tab();
        let rank = tab.active_number() % tab.panes.len();
        let next = &tab.panes[tab.visual_order()[rank]];
        let chosen = |pane: &Pane| {
            let free = pane.ready() && !pane.is_page() && !pane.grouped();
            one(pane, pane.selected().filter(|_| free)?)
        };
        by_age([chosen(self.pane())?, chosen(next)?])
    }

    pub(in crate::workspace::files) fn compare_across(&mut self, win: &Window) {
        if self.preview.is_none()
            && self.settle_selection(win)
            && let Some(pair) = self.pair_across()
        {
            self.begin_preview(win, None, Some(pair));
        }
    }

    /// The command for the file here and the one in the next pane.
    pub(in crate::workspace::files) fn compare_command(&self, win: &Window, menu: &mut Menu) {
        let own = self.pane().listed().and_then(|own| own.item());
        let Some(pair) = self.pair_across().filter(|_| own.is_some()) else {
            return;
        };
        let other = pair.iter().find(|one| Some(&one.item) != own.as_ref());
        let name = other.and_then(|one| one.item.path().file_name());
        let name = name.unwrap_or_default().display();
        let with = win.tr("Compare with", "Порівняти з");
        menu.action(COMPARE, &format!("{with} {name}"))
            .mark(COMPARE_MARK);
    }

    pub(super) fn loading_pair(&self, win: &Window, token: Token, pair: [One; 2]) -> Preview {
        let [first, second] = names([pair[0].item.path(), pair[1].item.path()]);
        let known = |name, one: &One| side(name, one.bytes, one.modified);
        let both = Both {
            sides: [known(first, &pair[0]), known(second, &pair[1])],
            outcome: Vec::new(),
            content: Content::Words(COMPARING),
        };
        let mut state = card(win, both, pair.map(|one| one.item));
        state.loading = Some(token);
        Preview::Picture(Box::new(state))
    }

    pub(super) fn request_pair(&mut self, win: &Window, token: Token, items: [Item; 2]) {
        self.preview_job = Some(token.clone());
        if !self.jobs.submit(move || {
            let data = Both::read(&items, || !cancelled(&token));
            Reply::Pair(token, data)
        }) {
            self.preview_job = None;
            self.refuse(win, UNAVAILABLE);
        }
    }

    pub(in crate::workspace::files) fn show_pair(
        &mut self,
        win: &Window,
        token: Token,
        data: io::Result<Both>,
    ) {
        if !self.finish_preview_job(win, &token) {
            return;
        }
        let Some(Preview::Picture(old)) = &self.preview else {
            return;
        };
        let (Ok(mut both), Some(items)) = (data, old.pair.clone()) else {
            return self.refuse(win, UNAVAILABLE);
        };
        let field = win.child(PREVIEW);
        if let Content::Text(found) = &mut both.content {
            // The lines that are left out say so in words.
            let line = |line: &str| match line.strip_prefix('~') {
                Some(count) => {
                    let n = count.parse().unwrap_or(0);
                    let en = ["same line", "same lines"];
                    let uk = ["однаковий рядок", "однакові рядки", "однакових рядків"];
                    format!("~{count} {} {}", counted(n), win.noun(n, en, uk))
                }
                None => line.to_owned(),
            };
            let lines: Vec<_> = found.text.split('\n').map(line).collect();
            found.text = lines.join("\n");
            reader::show(field, &found.text, Look::Changes);
        }
        // The empty card stays on the display until this one is complete.
        win.turn_page();
        let focus = win.focused() == PICTURE;
        let (details, letters) = (old.details, old.letters);
        let mut state = card(win, both, items);
        (state.details, state.letters) = (details, letters);
        if state.canvas.text() {
            state.found = reader::places(field);
            state.canvas.matches.set(Some((1, state.found.len())));
        }
        self.preview = Some(Preview::Picture(Box::new(state)));
        self.layout(win);
        if focus && win.tab_stop(PREVIEW) {
            win.focus(PREVIEW);
        }
    }

    /// The folder was read again. Only the same two files stay on show.
    pub(super) fn keeps_pair(&self, items: &[Item; 2]) -> bool {
        let now = self.chosen_pair().or_else(|| self.pair_across());
        now.is_some_and(|now| now.iter().all(|one| items.contains(&one.item)))
    }

    /// The usual look at one of both files.
    pub(super) fn leave_pair(&mut self, win: &Window, n: usize) {
        let Some(Preview::Picture(state)) = &self.preview else {
            return;
        };
        let Some(item) = state.pair.as_ref().map(|items| items[n].clone()) else {
            return;
        };
        let named = |pane: &Pane, row: &usize| {
            let same = |e: &Entry| Some(&*e.name) == item.path().file_name();
            pane.view.entry(*row).is_some_and(same)
                && one(pane, *row).is_some_and(|one| one.item == item)
        };
        let tab = self.tab();
        let active = tab.active;
        let order = std::iter::once(active).chain((0..tab.panes.len()).filter(|&n| n != active));
        let place = order.into_iter().find_map(|n| {
            let pane = tab.panes.get(n).filter(|pane| pane.ready())?;
            let row = (0..pane.view.len()).find(|row| named(pane, row))?;
            Some((n, row))
        });
        let Some((pane, row)) = place else {
            return self.end_preview(win);
        };
        if pane != active {
            self.activate_pane(win, pane);
        }
        self.show_row(win, row, None);
    }

    /// Nothing when the key means the same as for one file.
    pub(super) fn pair_key(
        &mut self,
        win: &Window,
        key: VIRTUAL_KEY,
        id: u16,
        mods: Modifiers,
    ) -> Option<Option<bool>> {
        const STEP: f64 = 0.02;
        let Some(Preview::Picture(state)) = &self.preview else {
            return None;
        };
        if state.pair.is_none() || matches!(id, PIC_FIND | PIC_ONE | PIC_OTHER) {
            return None;
        }
        let along = match key {
            VK_LEFT => -STEP,
            VK_RIGHT => STEP,
            VK_HOME => -1.,
            VK_END => 1.,
            // What belongs to one file has none here.
            VK_RETURN if matches!(id, PICTURE | PREVIEW) => return Some(Some(true)),
            VK_DELETE | VK_R => return Some(Some(true)),
            VK_C if !self.text_chosen(win) => return Some(Some(true)),
            VK_Z if mods.ctrl => return Some(Some(true)),
            _ => return None,
        };
        if !mods.plain() {
            return None;
        }
        if !state.canvas.compares() {
            return Some(None);
        }
        if state.canvas.step_line(along) {
            win.repaint(PICTURE);
        }
        Some(Some(true))
    }
}

const UNAVAILABLE: Caption = (
    "Comparison unavailable. If a file changed, refresh the list with F5.",
    "Порівняння недоступне. Якщо файл змінився, оновіть список клавішею F5.",
);

fn by_age(mut pair: [One; 2]) -> Option<[One; 2]> {
    if pair[0].item == pair[1].item {
        return None;
    }
    if pair[0].modified > pair[1].modified {
        pair.swap(0, 1);
    }
    Some(pair)
}

/// A card about both files and what was found.
fn card(win: &Window, both: Both, items: [Item; 2]) -> picture::State {
    let Both {
        sides,
        outcome,
        content,
    } = both;
    let known = Known {
        path: PathBuf::new(),
        folder: false,
        icon: (COMPARE_MARK, 0xc0c0c0),
        kind: Default::default(),
        size: Default::default(),
        label: None,
        created: None,
        place: Default::default(),
    };
    let (mut own, mut other, mut notice, mut text) = (None, None, None, None);
    match content {
        Content::Pictures(pictures) => {
            let [one, two] = *pictures;
            (own, other) = (Some(one), Some(two));
        }
        Content::Text(found) => text = Some(found.text),
        Content::Words(words) => notice = Some(words),
    }
    // A screen reader says what was found.
    let found = |own: usize| {
        let told = outcome.iter().map(|Fact(name, value)| {
            let name = [name.0, name.1][own];
            format!("{name}: {}", value[own])
        });
        told.collect::<Vec<_>>().join(", ")
    };
    let facts = Facts {
        brief: Fact(("", ""), [found(0), found(1)]),
        rows: Vec::new(),
        text: text.is_some(),
    };
    let layout = Layout::new(win.size(), win.dpi(), false);
    let canvas = Canvas::new(own, Some(facts), (0, None), known, layout, win.uk());
    canvas.notice.set(notice);
    let _ = canvas.pair.set(Pair::new(sides, outcome, other));
    let mut state = picture::State::new(canvas, None);
    state.pair = Some(items);
    state.text = text.map(|text| Text {
        text: plain(&text),
        encoding: Some(Encoding::Utf8),
        more: false,
        guessed: None,
    });
    state
}

/// The differences for the clipboard: no marks around the changed words, and
/// only words for the lines that are left out.
fn plain(text: &str) -> String {
    let line = |line: &str| match line.strip_prefix('~') {
        Some(rest) => format!("… {}", rest.split_once(' ').unwrap_or_default().1),
        None => line.replace([difference::BEGIN, difference::END], ""),
    };
    text.split('\n').map(line).collect::<Vec<_>>().join("\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_names_stand_after_their_folders_and_marks_stay_out_of_the_clipboard() {
        let named = |one, other| names([Path::new(one), Path::new(other)]);
        assert_eq!(named(r"C:\x\a.txt", r"C:\y\b.txt"), ["a.txt", "b.txt"]);
        assert_eq!(
            named(r"C:\x\a.txt", r"C:\y\A.txt"),
            [r"x\a.txt", r"y\A.txt"]
        );
        assert_eq!(named(r"C:\a.txt", r"D:\x\a.txt"), [r"C:\a.txt", r"x\a.txt"]);
        let text = " same\n-\u{1}old\u{2} word\n+\u{1}new\u{2} word\n~12 same lines";
        assert_eq!(
            plain(text),
            " same\r\n-old word\r\n+new word\r\n… same lines"
        );
        assert_eq!(percent(0.), ["None", "Немає"]);
        assert_eq!(percent(0.0004), ["< 0.1%", "< 0.1\u{a0}%"]);
        assert_eq!(percent(0.0432)[0], "4.3%");
    }
}
