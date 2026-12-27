//! Text of a file in a native rich edit field, so selection, wrapping and
//! screen readers work as everywhere. The field only receives markup that is
//! written here: every character of the file is escaped, nothing is parsed.
use super::*;
use crate::theme::rgb;
use code::{Kind, Open};
use std::fmt::Write;
use windows::Win32::UI::{
    Controls::RichEdit::*,
    HiDpi::GetDpiForWindow,
    Input::KeyboardAndMouse::{GetKeyState, VK_C, VK_CONTROL, VK_INSERT},
    Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
};

mod changes;
mod code;
mod keys;
mod page;
pub use code::Language;
use page::Page;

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
    /// A Markdown file as it is meant.
    Page,
    /// Two texts as one with what differs, see `changes`.
    Changes,
}

/// What a field shows. Kept for a change of the colours of Windows.
struct Shown {
    text: String,
    look: Look,
    marks: Vec<(i32, i32)>,
    /// The page that was made of the text, and the width it was made for.
    page: Option<(Page, i32)>,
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
    let page = fill(hwnd, &text, look, crate::theme::text_size() as i32);
    let shown = Shown {
        text,
        look,
        marks: Vec::new(),
        page,
    };
    let before = SHOWN.with_borrow_mut(|s| s.insert(hwnd.0 as isize, shown));
    keys::turned(hwnd, before.map(|shown| shown.look));
}

/// New colours for the text that is already there. It stays where it was read.
pub fn restyle(hwnd: HWND) {
    refill(hwnd, crate::theme::text_size() as i32);
}

fn refill(hwnd: HWND, zoom: i32) {
    // The field sends messages on the way, which look here.
    let Some(mut shown) = SHOWN.with_borrow_mut(|s| s.remove(&(hwnd.0 as isize))) else {
        return;
    };
    let mut chosen = CHARRANGE::default();
    send(hwnd, EM_EXGETSEL, 0, &raw mut chosen as isize);
    // Another scale breaks the lines at other places.
    let first = first_shown(hwnd);
    shown.page = fill(hwnd, &shown.text, shown.look, zoom);
    paint_marks(hwnd, &shown.marks, false);
    SHOWN.with_borrow_mut(|s| s.insert(hwnd.0 as isize, shown));
    send(hwnd, EM_EXSETSEL, 0, &raw const chosen as isize);
    show_line(hwnd, first);
}

/// The line with this character becomes the first one on show.
fn show_line(hwnd: HWND, at: isize) {
    let line = send(hwnd, EM_EXLINEFROMCHAR, 0, at);
    let now = send(hwnd, EM_GETFIRSTVISIBLELINE, 0, 0);
    send(hwnd, EM_LINESCROLL, 0, line - now);
}

/// The width of the field in the lengths of the markup, at this zoom.
fn width(hwnd: HWND, zoom: i32) -> i32 {
    let mut r = RECT::default();
    let _ = unsafe { GetClientRect(hwnd, &mut r) };
    // The size of the text is in the zoom already.
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
    (r.right * 1440 / dpi * 100 / zoom.max(1)).max(3000)
}

/// The link at this point of the screen: where its line is there, and its
/// address.
pub fn link_at(hwnd: HWND, point: POINT) -> Option<(RECT, String)> {
    SHOWN.with_borrow(|s| {
        let (page, _) = s.get(&(hwnd.0 as isize))?.page.as_ref()?;
        let mut at = point;
        let _ = unsafe { ScreenToClient(hwnd, &mut at) };
        let point = POINTL { x: at.x, y: at.y };
        let near = send(hwnd, EM_CHARFROMPOS, 0, &raw const point as isize) as i32;
        let (range, address) = page.links.iter().find(|l| l.0.contains(&near))?;
        let place = |n: i32| {
            let mut at = POINTL::default();
            send(hwnd, EM_POSFROMCHAR, &raw mut at as usize, n as isize);
            at
        };
        // The nearest character answers also for the ground beside the text.
        let (here, next) = (place(near), place(near + 1));
        let (from, end) = (place(range.start), place(range.end));
        let left = if from.y == here.y { from.x } else { here.x };
        let right = [end, next]
            .iter()
            .filter(|p| p.y == here.y)
            .map(|p| p.x)
            .max();
        let size = pixels(20, crate::theme::dpi(hwnd));
        let mut area = RECT {
            left,
            top: here.y,
            right: right.unwrap_or(here.x + size),
            bottom: here.y + size,
        };
        if !picture::contains(area, at) {
            return None;
        }
        let mut corner = POINT::default();
        unsafe {
            let _ = ClientToScreen(hwnd, &mut corner);
            let _ = OffsetRect(&mut area, corner.x, corner.y);
        }
        Some((area, address.clone()))
    })
}

/// The address of the link that the chosen place is in.
pub fn link_chosen(hwnd: HWND) -> Option<String> {
    let mut range = CHARRANGE::default();
    send(hwnd, EM_EXGETSEL, 0, &raw mut range as isize);
    SHOWN.with_borrow(|s| {
        let (page, _) = s.get(&(hwnd.0 as isize))?.page.as_ref()?;
        let here = |link: &&(std::ops::Range<i32>, String)| {
            link.0.start <= range.cpMin && range.cpMax <= link.0.end
        };
        page.links.iter().find(here).map(|link| link.1.clone())
    })
}

#[cfg(test)]
pub fn links(hwnd: HWND) -> Vec<(std::ops::Range<i32>, String)> {
    SHOWN.with_borrow(|s| {
        let page = s.get(&(hwnd.0 as isize)).and_then(|s| s.page.as_ref());
        page.map(|page| page.0.links.clone()).unwrap_or_default()
    })
}

/// Goes to the heading that a link inside of the text names.
pub fn go_to(hwnd: HWND, name: &str) {
    let at = SHOWN.with_borrow(|s| {
        let (page, _) = s.get(&(hwnd.0 as isize))?.page.as_ref()?;
        page.head(name)
    });
    if let Some(at) = at {
        select(hwnd, None);
        show_line(hwnd, at as isize);
    }
}

/// The places that differ in a comparison.
pub fn places(hwnd: HWND) -> Vec<(i32, i32)> {
    SHOWN.with_borrow(|s| {
        let page = s.get(&(hwnd.0 as isize)).and_then(|s| s.page.as_ref());
        page.map(|(page, _)| page.places.clone())
            .unwrap_or_default()
    })
}

/// Goes to a place, with two of the lines before it.
pub fn bring(hwnd: HWND, place: (i32, i32)) {
    select(hwnd, None);
    show_line(hwnd, place.0 as isize);
    send(hwnd, EM_LINESCROLL, 0, -2);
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

fn fill(hwnd: HWND, text: &str, look: Look, zoom: i32) -> Option<(Page, i32)> {
    let mut contrast = false;
    let (page, inks) = STATE.with_borrow(|s| {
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
            Look::Changes => color(0xf2a7a7),
            _ if t.contrast => t.text,
            _ => t.accent,
        };
        let [string, number, name] = [0x9fce9f, 0xe8b98a, 0x93c0e4].map(color);
        let ground = page(look, t);
        let [line, block, below] = match t.contrast {
            true => [t.text, ground, ground],
            // Behind the words that were changed.
            false if look == Look::Changes => [0x3a3a40, 0x5c2b30, 0x24502f].map(rgb),
            false => [rgb(0x3a3a40), rgb(0x2a2a2d), ground],
        };
        contrast = t.contrast;
        Some((
            ground,
            [
                text, t.faint, heading, string, number, name, t.text, line, block, below, name,
            ],
        ))
    })?;
    let width = width(hwnd, zoom);
    let made = match look {
        Look::Page => Some(page::page(text, width)),
        Look::Changes => Some(changes::page(text, contrast)),
        _ => None,
    };
    let markup = match &made {
        Some(page) => {
            let mut out = head(&inks);
            out.push_str(&page.markup);
            out.push('}');
            out
        }
        None => markup(text, look, inks[..6].try_into().unwrap_or_default()),
    };
    let mut rest = markup.as_bytes();
    let mut stream = EDITSTREAM {
        dwCookie: &raw mut rest as usize,
        dwError: 0,
        pfnCallback: Some(feed),
    };
    send(hwnd, EM_SETBKGNDCOLOR, 0, page.0 as isize);
    send(hwnd, EM_STREAMIN, SF_RTF as usize, &raw mut stream as isize);
    // The markup knows only the scale of the display.
    send(hwnd, EM_SETZOOM, zoom as usize, 100);
    send(hwnd, EM_SETSEL, 0, 0);
    made.map(|mut page| {
        page.markup = String::new();
        (page, width)
    })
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

/// The fonts and the colours.
fn head(inks: &[COLORREF]) -> String {
    let mut out = String::from(
        r"{\rtf1\ansi\uc0\deff0{\fonttbl{\f0\fnil Inter;}{\f1\fmodern Consolas;}}{\colortbl;",
    );
    for COLORREF(c) in inks {
        let (r, g, b) = (c & 255, c >> 8 & 255, c >> 16 & 255);
        let _ = write!(out, r"\red{r}\green{g}\blue{b};");
    }
    out.push('}');
    out
}

/// The colour of a piece of code.
fn ink(kind: Kind) -> &'static str {
    match kind {
        Kind::Plain => r"\cf1 ",
        Kind::Comment => r"\cf2 ",
        Kind::Word => r"\cf3 ",
        Kind::Text => r"\cf4 ",
        Kind::Number => r"\cf5 ",
        Kind::Name => r"\cf6 ",
    }
}

/// The colours are of the text, its line numbers, its headings or key words, then
/// of the strings, numbers and names in code. Lengths are twentieths of a point,
/// 15 for a pixel at 100%.
fn markup(text: &str, look: Look, inks: [COLORREF; 6]) -> String {
    let mut out = head(&inks);
    out.reserve(text.len() * 2 + 512);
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
                out.push_str(ink(kind));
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
    if zoom(hwnd) != size {
        send(hwnd, EM_SETZOOM, size as usize, 100);
    }
    // A table has the width of the page.
    let width = width(hwnd, size);
    let other = SHOWN.with_borrow(|s| {
        let page = s.get(&(hwnd.0 as isize)).and_then(|s| s.page.as_ref());
        page.is_some_and(|(page, made)| page.rows && *made != width)
    });
    if other {
        refill(hwnd, size);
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
    let own = SHOWN.with_borrow_mut(|s| {
        let shown = s.get_mut(&(hwnd.0 as isize))?;
        let before = std::mem::replace(&mut shown.marks, places.to_vec());
        (shown.look == Look::Changes).then_some(before)
    });
    match own {
        // It has marks of its own, which come back only with the text.
        Some(before) if before.is_empty() && places.is_empty() => {}
        Some(_) => refill(hwnd, zoom(hwnd)),
        None => paint_marks(hwnd, places, true),
    }
}

/// The size of the letters now, in percent.
fn zoom(hwnd: HWND) -> i32 {
    let (mut now, mut all) = (0i32, 0i32);
    let read = (&raw mut now as usize, &raw mut all as isize);
    send(hwnd, EM_GETZOOM, read.0, read.1);
    match (now, all) {
        (0, _) | (_, 0) => 100,
        _ => now * 100 / all,
    }
}

/// `anew` when the text can have marks already.
fn paint_marks(hwnd: HWND, places: &[(i32, i32)], anew: bool) {
    if !anew && places.is_empty() {
        return;
    }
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
    if anew {
        let all = SCF_ALL as usize;
        send(hwnd, EM_SETCHARFORMAT, all, &raw const look as isize);
    }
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
        match shown.look {
            Look::Table => Some(part(&shown.text, range)),
            Look::Changes => Some(changes::part(&shown.text, range)),
            _ => None,
        }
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
            WM_KEYDOWN => {
                let native = || DefSubclassProc(hwnd, msg, w, l);
                if let Some(result) = keys::press(hwnd, w, native) {
                    keys::hide_caret(hwnd);
                    return result;
                }
            }
            // The same key as a character.
            WM_CHAR if w.0 == 3 => return LRESULT(0),
            WM_SETCURSOR if l.0 as u16 == HTCLIENT as u16 => {
                let mut at = POINT::default();
                let _ = GetCursorPos(&mut at);
                if link_at(hwnd, at).is_some()
                    && let Ok(hand) = LoadCursorW(None, IDC_HAND)
                {
                    SetCursor(Some(hand));
                    return LRESULT(1);
                }
            }
            // A drag over a link chooses text and opens nothing.
            WM_LBUTTONUP => {
                let result = DefSubclassProc(hwnd, msg, w, l);
                keys::hide_caret(hwnd);
                let mut at = POINT {
                    x: i32::from(l.0 as i16),
                    y: i32::from((l.0 >> 16) as i16),
                };
                let _ = ClientToScreen(hwnd, &mut at);
                if let Some((_, address)) = link_at(hwnd, at)
                    && selected(hwnd).is_empty()
                {
                    let id = GetDlgCtrlID(hwnd) as u16;
                    crate::workspace::window::emit(crate::workspace::window::Event::Link(
                        id, address,
                    ));
                }
                return result;
            }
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
        if matches!(
            msg,
            WM_SETFOCUS | WM_KEYDOWN | WM_LBUTTONDOWN | WM_PAINT | WM_SIZE
        ) {
            keys::hide_caret(hwnd);
        }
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
