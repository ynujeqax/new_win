//! Text of a file in a native rich edit field, so selection, wrapping and
//! screen readers work as everywhere. The field only receives markup that is
//! written here: every character of the file is escaped, nothing is parsed.
use super::*;
use crate::theme::rgb;
use code::{Kind, Open};
use std::fmt::Write;
use windows::Win32::UI::{
    Controls::RichEdit::*,
    Input::KeyboardAndMouse::{GetKeyState, VK_C, VK_CONTROL, VK_INSERT},
    Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
};

mod code;
pub use code::Language;

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    /// A line of the program itself.
    Message,
    /// Numbered lines in a font of equal widths.
    Lines,
    /// The same with colours.
    Code(&'static Language),
    /// The same with headings.
    Markdown,
    /// The same with columns that a tab leads to.
    Table,
    /// Paragraphs of a document in the font of the program.
    Prose,
}

/// What a field shows. Kept for a change of the colours of Windows.
struct Shown {
    text: String,
    look: Look,
    marks: Vec<(i32, i32)>,
}

thread_local! {
    static SHOWN: RefCell<HashMap<isize, Shown>> = RefCell::default();
}

pub fn attach(hwnd: HWND) {
    const LIMIT: isize = 1 << 24;
    send(hwnd, EM_EXLIMITTEXT, 0, LIMIT);
    unsafe {
        let _ = SetWindowSubclass(hwnd, Some(reader_proc), 1, 0);
    }
    // The window gave the field its medium font, and the markup keeps weights.
    let mut normal = CHARFORMAT2W::default();
    normal.Base.cbSize = size_of::<CHARFORMAT2W>() as u32;
    normal.Base.dwMask = CFM_WEIGHT;
    normal.wWeight = 400;
    send(hwnd, EM_SETCHARFORMAT, 0, &raw const normal as isize);
    // A choice of the mouse and a found place show without the keyboard too.
    let keep = ECO_NOHIDESEL as isize;
    send(hwnd, EM_SETOPTIONS, ECOOP_OR as usize, keep);
    scroll::attach(hwnd);
    show(hwnd, "", Look::Message);
}

pub fn show(hwnd: HWND, text: &str, look: Look) {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    fill(hwnd, &text, look);
    let marks = Vec::new();
    SHOWN.with_borrow_mut(|s| s.insert(hwnd.0 as isize, Shown { text, look, marks }));
}

/// New colours for the text that is already there. It stays where it was read.
pub fn restyle(hwnd: HWND) {
    SHOWN.with_borrow(|s| {
        if let Some(Shown { text, look, marks }) = s.get(&(hwnd.0 as isize)) {
            let mut chosen = CHARRANGE::default();
            send(hwnd, EM_EXGETSEL, 0, &raw mut chosen as isize);
            // Another scale breaks the lines at other places.
            let first = first_shown(hwnd);
            fill(hwnd, text, *look);
            paint_marks(hwnd, marks);
            send(hwnd, EM_EXSETSEL, 0, &raw const chosen as isize);
            let line = send(hwnd, EM_EXLINEFROMCHAR, 0, first);
            let now = send(hwnd, EM_GETFIRSTVISIBLELINE, 0, 0);
            send(hwnd, EM_LINESCROLL, 0, line - now);
        }
    });
}

/// The character that begins the first line on show.
fn first_shown(hwnd: HWND) -> isize {
    let line = send(hwnd, EM_GETFIRSTVISIBLELINE, 0, 0);
    send(hwnd, EM_LINEINDEX, line as usize, 0).max(0)
}

fn page(look: Look, t: &Theme) -> COLORREF {
    if t.contrast || look == Look::Message {
        t.bg
    } else {
        // The same as the card around it.
        rgb(0x0f0f0f)
    }
}

/// The colour behind the text. Nothing for any other control.
pub(super) fn ground(hwnd: HWND, t: &Theme) -> Option<COLORREF> {
    let look = SHOWN.with_borrow(|s| s.get(&(hwnd.0 as isize)).map(|s| s.look));
    look.map(|look| page(look, t))
}

pub(super) fn is(hwnd: HWND) -> bool {
    SHOWN.with_borrow(|s| s.contains_key(&(hwnd.0 as isize)))
}

pub(super) fn scroll_by(hwnd: HWND, pixels: i32) {
    let mut at = POINT::default();
    send(hwnd, EM_GETSCROLLPOS, 0, &raw mut at as isize);
    at.y += pixels;
    send(hwnd, EM_SETSCROLLPOS, 0, &raw const at as isize);
}

fn fill(hwnd: HWND, text: &str, look: Look) {
    let Some((page, inks)) = STATE.with_borrow(|s| {
        let t = s.theme.as_ref()?;
        let text = if look == Look::Message {
            t.text
        } else {
            t.soft
        };
        let color = |hex| if t.contrast { t.text } else { rgb(hex) };
        // The accent may be any colour, also the one of the numbers.
        let heading = match look {
            Look::Code(_) => color(0xc3b1f5),
            _ if t.contrast => t.text,
            _ => t.accent,
        };
        let [string, number, name] = [0x9fce9f, 0xe8b98a, 0x93c0e4].map(color);
        Some((
            page(look, t),
            [text, t.faint, heading, string, number, name],
        ))
    }) else {
        return;
    };
    let markup = markup(text, look, inks);
    let mut rest = markup.as_bytes();
    let mut stream = EDITSTREAM {
        dwCookie: &raw mut rest as usize,
        dwError: 0,
        pfnCallback: Some(feed),
    };
    send(hwnd, EM_SETBKGNDCOLOR, 0, page.0 as isize);
    send(hwnd, EM_STREAMIN, SF_RTF as usize, &raw mut stream as isize);
    // The markup knows only the scale of the display.
    let size = crate::theme::text_size() as usize;
    send(hwnd, EM_SETZOOM, size, 100);
    send(hwnd, EM_SETSEL, 0, 0);
}

unsafe extern "system" fn feed(cookie: usize, to: *mut u8, room: i32, done: *mut i32) -> u32 {
    unsafe {
        let rest = &mut *(cookie as *mut &[u8]);
        let count = rest.len().min(usize::try_from(room).unwrap_or(0));
        to.copy_from_nonoverlapping(rest.as_ptr(), count);
        *done = count as i32;
        *rest = &rest[count..];
    }
    0
}

/// The colours are of the text, its line numbers, its headings or key words, then
/// of the strings, numbers and names in code. Lengths are twentieths of a point,
/// 15 for a pixel at 100%.
fn markup(text: &str, look: Look, inks: [COLORREF; 6]) -> String {
    let mut out = String::with_capacity(text.len() * 2 + 512);
    out.push_str(
        r"{\rtf1\ansi\uc0\deff0{\fonttbl{\f0\fnil Inter;}{\f1\fmodern Consolas;}}{\colortbl;",
    );
    for COLORREF(c) in inks {
        let (r, g, b) = (c & 255, c >> 8 & 255, c >> 16 & 255);
        let _ = write!(out, r"\red{r}\green{g}\blue{b};");
    }
    out.push('}');
    if look == Look::Message {
        out.push_str(r"\pard\plain\b0\li105\ri105\f0\fs21\cf1 ");
        escape(&mut out, text);
        out.push('}');
        return out;
    }
    const LINE: &str = r"\sl-330\slmult0";
    if look == Look::Prose {
        let _ = write!(out, r"\pard\plain\b0\li330\ri330{LINE}\f0\fs20");
        lines(&mut out, text, look);
        return out;
    }
    // One list for the whole text: its right-aligned numbers are the lines.
    const LEVEL: &str = r"\fi-240\li960\ri240\tx960";
    let _ = write!(
        out,
        r"{{\*\listtable{{\list\listtemplateid1{{\listlevel\levelnfc0\leveljc2\levelfollow0\levelstartat1{{\leveltext\'01\'00;}}{{\levelnumbers\'01;}}{LEVEL}}}\listid1}}}}{{\*\listoverridetable{{\listoverride\listid1\listoverridecount0\ls1}}}}\pard\plain\b0\ls1\ilvl0{LEVEL}"
    );
    let _ = write!(out, r"{LINE}\f1\fs20");
    lines(&mut out, text, look);
    out
}

/// How many letters wide the columns are. A long value goes over its column.
fn columns(text: &str) -> Vec<usize> {
    const MOST: usize = 32;
    let mut widths = Vec::new();
    for line in text.split('\n') {
        for (n, cell) in line.split('\t').enumerate() {
            let width = cell.chars().count().min(MOST);
            if n == widths.len() {
                widths.push(width);
            }
            widths[n] = width.max(widths[n]);
        }
    }
    widths
}

/// The values of a row, each with the number of spaces up to the next one. The
/// last has none. With tabs the field would not break a long row: what a tab
/// leads out of the page stays there.
fn cells<'a>(line: &'a str, widths: &[usize]) -> impl Iterator<Item = (&'a str, usize)> {
    let mut rest = line.split('\t').peekable();
    let (mut at, mut next, mut widths) = (0, 0, widths.iter());
    std::iter::from_fn(move || {
        let cell = rest.next()?;
        // All letters have the same width, and two stay between the columns.
        next += widths.next()? + 2;
        at += cell.chars().count();
        let gap = rest.peek().map_or(0, |_| next.saturating_sub(at).max(2));
        at += gap;
        Some((cell, gap))
    })
}

fn lines(out: &mut String, text: &str, look: Look) {
    let mut fenced = false;
    let mut open = Open::default();
    let widths = match look {
        Look::Table => columns(text),
        _ => Vec::new(),
    };
    for line in text.split('\n') {
        let fence = line.trim_start().starts_with("```");
        fenced ^= fence;
        let heading = look == Look::Markdown && !fenced && !fence && heading(line);
        // A line is higher than its letters, and the field puts all of the rest
        // above them. Raised by half of it they stand in the middle, and so
        // does the selection around them.
        out.push_str(if heading {
            r"{\up4\fs21\cf3\b "
        } else {
            r"{\up4\fs21\cf1 "
        });
        if look == Look::Table {
            for (cell, gap) in cells(line, &widths) {
                escape(out, cell);
                out.extend(std::iter::repeat_n(' ', gap));
            }
        } else if let Look::Code(language) = look {
            for (kind, range) in language.pieces(line, &mut open) {
                out.push_str(match kind {
                    Kind::Plain => r"\cf1 ",
                    Kind::Comment => r"\cf2 ",
                    Kind::Word => r"\cf3 ",
                    Kind::Text => r"\cf4 ",
                    Kind::Number => r"\cf5 ",
                    Kind::Name => r"\cf6 ",
                });
                escape(out, &line[range]);
            }
        } else {
            escape(out, line);
        }
        // The number has the look of the end of its line.
        out.push_str("}\\up4\\cf2\\par\n");
    }
    out.push('}');
}

fn heading(line: &str) -> bool {
    let rest = line.trim_start_matches('#');
    (1..=6).contains(&(line.len() - rest.len())) && rest.starts_with([' ', '\t'])
}

fn escape(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '\\' | '{' | '}' => out.extend(['\\', c]),
            '\t' => out.push_str(r"\tab "),
            '\n' => out.push_str("\\par\n"),
            ' '..='~' => out.push(c),
            _ if c.is_control() => out.push(' '),
            _ => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    let _ = write!(out, r"\u{} ", *unit as i16);
                }
            }
        }
    }
}

/// The size of the letters in percent, besides the choice of Windows.
pub fn enlarge(hwnd: HWND, percent: i32) {
    let size = crate::theme::text_size() as i32 * percent / 100;
    let (mut now, mut all) = (0i32, 0i32);
    let read = (&raw mut now as usize, &raw mut all as isize);
    send(hwnd, EM_GETZOOM, read.0, read.1);
    if (now, all) != (size, 100) {
        send(hwnd, EM_SETZOOM, size as usize, 100);
    }
}

/// Enough to see where they are. More would only hold the window.
const MATCHES: usize = 1000;

/// The places of the words, without a difference between large and small letters.
pub fn find(hwnd: HWND, words: &str) -> Vec<(i32, i32)> {
    let words = HSTRING::from(words);
    let mut found = Vec::new();
    let mut from = 0;
    while !words.is_empty() && found.len() < MATCHES {
        let mut what = FINDTEXTEXW {
            chrg: CHARRANGE {
                cpMin: from,
                cpMax: -1,
            },
            lpstrText: windows::core::PCWSTR(words.as_ptr()),
            ..Default::default()
        };
        const DOWN: usize = 1; // FR_DOWN
        let at = send(hwnd, EM_FINDTEXTEXW, DOWN, &raw mut what as isize);
        if at < 0 || what.chrgText.cpMax <= from {
            break;
        }
        found.push((what.chrgText.cpMin, what.chrgText.cpMax));
        from = what.chrgText.cpMax;
    }
    found
}

/// Makes these places stand out and all others not.
pub fn mark(hwnd: HWND, places: &[(i32, i32)]) {
    SHOWN.with_borrow_mut(|s| {
        if let Some(shown) = s.get_mut(&(hwnd.0 as isize)) {
            shown.marks = places.to_vec();
        }
    });
    paint_marks(hwnd, places);
}

fn paint_marks(hwnd: HWND, places: &[(i32, i32)]) {
    let Some(contrast) = STATE.with_borrow(|s| s.theme.as_ref().map(|t| t.contrast)) else {
        return;
    };
    // The colours of a contrast theme can be read only on their own ground, so
    // there the places have a line under them.
    let (mask, none, some) = if contrast {
        (CFM_UNDERLINE, Default::default(), CFE_UNDERLINE)
    } else {
        (CFM_BACKCOLOR, CFE_AUTOBACKCOLOR, Default::default())
    };
    let mut look = CHARFORMAT2W::default();
    look.Base.cbSize = size_of::<CHARFORMAT2W>() as u32;
    look.Base.dwMask = mask;
    look.Base.dwEffects = none;
    let mut at = POINT::default();
    send(hwnd, EM_GETSCROLLPOS, 0, &raw mut at as isize);
    send(hwnd, WM_SETREDRAW, 0, 0);
    send(
        hwnd,
        EM_SETCHARFORMAT,
        SCF_ALL as usize,
        &raw const look as isize,
    );
    look.Base.dwEffects = some;
    look.crBackColor = rgb(0x4a3f7a);
    for &place in places {
        let range = CHARRANGE {
            cpMin: place.0,
            cpMax: place.1,
        };
        send(hwnd, EM_EXSETSEL, 0, &raw const range as isize);
        send(
            hwnd,
            EM_SETCHARFORMAT,
            SCF_SELECTION as usize,
            &raw const look as isize,
        );
    }
    send(hwnd, WM_SETREDRAW, 1, 0);
    send(hwnd, EM_SETSCROLLPOS, 0, &raw const at as isize);
    let _ = unsafe { InvalidateRect(Some(hwnd), None, true) };
}

/// Shows one place as the selection, or none and stays where it is.
pub fn select(hwnd: HWND, place: Option<(i32, i32)>) {
    // The keyboard goes on from the first line on show.
    let first = first_shown(hwnd) as i32;
    let (from, to) = place.unwrap_or((first, first));
    let range = CHARRANGE {
        cpMin: from,
        cpMax: to,
    };
    let mut at = POINT::default();
    send(hwnd, EM_GETSCROLLPOS, 0, &raw mut at as isize);
    send(hwnd, EM_EXSETSEL, 0, &raw const range as isize);
    if place.is_some() {
        send(hwnd, EM_SCROLLCARET, 0, 0);
    } else {
        send(hwnd, EM_SETSCROLLPOS, 0, &raw const at as isize);
    }
}

/// The selection without the numbers, colours and fonts of the field.
pub fn selected(hwnd: HWND) -> String {
    let mut range = CHARRANGE::default();
    send(hwnd, EM_EXGETSEL, 0, &raw mut range as isize);
    let sheet = SHOWN.with_borrow(|s| {
        let shown = s.get(&(hwnd.0 as isize))?;
        (shown.look == Look::Table).then(|| part(&shown.text, range))
    });
    if let Some(text) = sheet {
        return text;
    }
    let length = usize::try_from(range.cpMax - range.cpMin).unwrap_or(0);
    let mut units = vec![0u16; length + 1];
    let count = send(hwnd, EM_GETSELTEXT, 0, units.as_mut_ptr() as isize);
    units.truncate(usize::try_from(count).unwrap_or(0).min(length));
    String::from_utf16_lossy(&units).replace('\r', "\r\n")
}

/// A part of a sheet as it is in the file, with tabs in place of the spaces.
fn part(text: &str, range: CHARRANGE) -> String {
    let (from, to) = (range.cpMin.max(0) as usize, range.cpMax.max(0) as usize);
    let widths = columns(text);
    let (mut out, mut at) = (String::new(), 0);
    for line in text.split('\n') {
        for (cell, gap) in cells(line, &widths) {
            for letter in cell.chars() {
                if (from..to).contains(&at) {
                    out.push(letter);
                }
                at += letter.len_utf16();
            }
            // A double click takes the spaces after a word too.
            if gap > 0 && from <= at && at + gap < to {
                out.push('\t');
            }
            at += gap;
        }
        if (from..to).contains(&at) {
            out.push_str("\r\n");
        }
        at += 1;
        if at >= to {
            break;
        }
    }
    out
}

pub fn copy(hwnd: HWND) {
    let text = selected(hwnd);
    if !text.is_empty() {
        // Another program can hold the clipboard. The selection stays.
        let _ = crate::clipboard::copy(hwnd, &text);
    }
}

unsafe extern "system" fn reader_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        match msg {
            WM_NCDESTROY => {
                let _ = RemoveWindowSubclass(hwnd, Some(reader_proc), id);
                SHOWN.with_borrow_mut(|s| s.remove(&(hwnd.0 as isize)));
            }
            // The field would parse a text that looks like markup.
            WM_SETTEXT => {
                let text = windows::core::PCWSTR(l.0 as *const u16);
                let text = if text.is_null() {
                    String::new()
                } else {
                    String::from_utf16_lossy(text.as_wide())
                };
                show(hwnd, &text, Look::Message);
                return LRESULT(1);
            }
            // The fonts belong to the markup.
            WM_SETFONT => return LRESULT(0),
            WM_COPY => {
                copy(hwnd);
                return LRESULT(0);
            }
            WM_KEYDOWN
                if [VK_C.0, VK_INSERT.0].contains(&(w.0 as u16))
                    && GetKeyState(VK_CONTROL.0.into()) < 0 =>
            {
                copy(hwnd);
                return LRESULT(0);
            }
            // The same key as a character.
            WM_CHAR if w.0 == 3 => return LRESULT(0),
            // The window shows its own menu.
            WM_RBUTTONUP | WM_CONTEXTMENU => return DefWindowProcW(hwnd, msg, w, l),
            WM_WINDOWPOSCHANGING if l.0 != 0 => scroll::widen(hwnd, &mut *(l.0 as *mut WINDOWPOS)),
            WM_PRINT if !scroll::native(hwnd) => {
                scroll::follow(hwnd, true);
                return scroll::print(hwnd, HDC(w.0 as *mut _), |dc| {
                    DefSubclassProc(hwnd, msg, WPARAM(dc.0 as usize), l)
                });
            }
            _ => {}
        }
        let result = DefSubclassProc(hwnd, msg, w, l);
        // Drawing makes the field count its lines, and a timer of its own counts
        // the rest of a long text. A new page is printed first, and the bar has
        // to be in that picture.
        if matches!(msg, WM_PAINT | WM_PRINTCLIENT | WM_SIZE | WM_TIMER) {
            scroll::follow(hwnd, msg == WM_PRINTCLIENT);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_cannot_add_markup_and_only_real_headings_stand_out() {
        let mut inks = [COLORREF(0); 6];
        inks[0] = COLORREF(0x0000ff);
        let out = markup(
            "# A {\\b}\n```\n# B\n```\n#C\tЖ\u{1f642}",
            Look::Markdown,
            inks,
        );
        assert!(out.contains(r"\red255\green0\blue0;"));
        assert!(out.contains("{\\up4\\fs21\\cf3\\b # A \\{\\\\b\\}}\\up4\\cf2\\par\n"));
        assert!(out.contains(r"{\up4\fs21\cf1 # B}"));
        assert!(out.contains(r"{\up4\fs21\cf1 #C\tab \u1046 \u-10179 \u-8638 }"));
        assert_eq!(out.matches(r"\cf2\par").count(), 5);
        let sheet = markup("Ціна\t1\nb\t2", Look::Table, inks);
        assert!(
            sheet.contains(r"\u1072   1}") && sheet.contains("b     2}"),
            "{sheet}"
        );
        // A long value moves only the next one.
        let long = "x".repeat(40);
        let text = format!("{long}\tb\tc\n1\t2222222222\t3");
        let widths = columns(&text);
        let rows = text.split('\n').map(|line| cells(line, &widths));
        let gaps: Vec<Vec<_>> = rows.map(|row| row.map(|c| c.1).collect()).collect();
        assert_eq!(gaps, [[2, 3, 0], [33, 2, 0]]);
        let part = |text, from, to| {
            let mut range = CHARRANGE::default();
            (range.cpMin, range.cpMax) = (from, to);
            part(text, range)
        };
        assert_eq!(part(&text, 39, 47), "x\tb\tc");
        assert_eq!(part(&text, 46, 50), "c\r\n1");
        assert_eq!(part("🙂\tb", 3, 5), "b");
        let prose = markup("# A\tb", Look::Prose, inks);
        assert!(prose.contains(r"{\up4\fs21\cf1 # A\tab b}") && !prose.contains("list"));
        let plain = markup("# A", Look::Lines, inks);
        assert!(plain.contains(r"{\up4\fs21\cf1 # A}"));
        let code = Look::Code(Language::of("json").unwrap());
        let code = markup("{\"a\": 1", code, inks);
        assert!(
            code.contains(r#"\cf1 \cf1 \{\cf6 "a"\cf1 : \cf5 1}"#),
            "{code}"
        );
    }
}
