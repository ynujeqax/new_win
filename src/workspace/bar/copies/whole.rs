//! One copied thing as a whole, on a page of its own in the panel.
use super::*;
use std::path::PathBuf;
use windows::Win32::Graphics::Gdi::HFONT;

pub(super) const BACK: u16 = flyout::FIRST_ID + 200;
pub(super) const PASTE: u16 = BACK + 1;
/// Opens the link, pastes a text without its look, or keeps a picture above
/// all windows.
pub(super) const OTHER: u16 = BACK + 2;
pub(super) const PIN: u16 = BACK + 3;
pub(super) const REMOVE: u16 = BACK + 4;
/// The ways to write a color. A click pastes one.
pub(super) const WAY: u16 = BACK + 5;
pub(super) const DRAW: u16 = BACK + 8;

/// Where the thing itself begins, and what the buttons below it take.
const FROM: i32 = 54;
const BELOW: i32 = 56;
const WIDE: i32 = WIDTH - 24;
/// From the edge of the sheet to its words, and one line of them.
const INNER: i32 = 14;
const LINE: i32 = 20;
/// From the edge of the sheet to a picture on it.
const MAT: i32 = 8;
/// One way to write a color.
const ROW: i32 = 34;
/// The letters that are shown. Nobody reads more in a panel.
const LETTERS: usize = 10_000;
/// How large the code of a link may be. A long one has more squares.
const CODES: [i32; 2] = [200, 264];
/// The longer side of a picture, enough for a large scale.
const EDGE: u32 = 1200;

/// What the page shows of it.
enum Body {
    /// The words and their height in lines of the screen.
    Words(String, i32),
    /// A picture and its size in pixels. The small one of the list stands in
    /// for it until a worker has read it.
    Picture(Option<Art>, (u32, u32)),
    /// A color, with the ways to write it below.
    Color(Option<Art>),
}

pub(super) struct Whole {
    pub id: u32,
    body: Body,
    /// A color or a text as other programs may want it.
    ways: Vec<(&'static str, String)>,
    /// A link for the camera of a phone, and its side.
    code: Option<(Art, i32)>,
    detail: String,
    /// It is not on the screen before its picture has been read.
    pub waits: bool,
    /// How far the words are scrolled, and how far they can be.
    offset: i32,
    most: i32,
}

/// What a worker has to read for the page.
pub(super) enum Source {
    Png(std::sync::Arc<[u8]>),
    File(PathBuf),
}

impl Source {
    pub fn read(self) -> Option<Bitmap> {
        match self {
            Self::Png(png) => image::of_png(&png, EDGE).ok(),
            Self::File(file) => image::small(&file, EDGE).ok(),
        }
    }
}

/// The code of a link, black on white with its edge, in whole pixels.
fn code(win: &Window, link: &str) -> Option<(Art, i32)> {
    let code = qr::Code::new(link)?;
    let count = code.side as i32 + 8;
    let most = CODES.iter().map(|&side| win.px(side) / count);
    let square = most.into_iter().find(|&square| square > 2)?;
    // Only as large as its squares, with an edge of four of them.
    let dpi = win.dpi() as i32;
    let side = (square * count * 96 + dpi - 1) / dpi;
    let all = win.px(side);
    let from = (all - square * code.side as i32) / 2;
    let mut picture = crate::surface::Surface::new(all, all)?;
    for (n, pixel) in (0..).zip(picture.pixels_mut()) {
        let at = |v: i32| usize::try_from((v - from).div_euclid(square)).ok();
        let dark = match (at(n % all), at(n / all)) {
            (Some(x), Some(y)) if x < code.side && y < code.side => code.dark(x, y),
            _ => false,
        };
        *pixel = if dark { 0xff10_1010 } else { 0xffff_ffff };
    }
    Some((Art(Rc::new(picture)), side))
}

/// What stands above the page.
fn title(win: &Window, copied: &Copied) -> String {
    match &copied.content {
        Content::Text(text, _) if color(text).is_some() => line(text),
        Content::Text(text, _) if site(text).is_some() => win.tr("Link", "Посилання").into(),
        Content::Text(..) => win.tr("Text", "Текст").into(),
        Content::Picture(_) => win.tr("Picture", "Зображення").into(),
        Content::Files(files, _) => match &files[..] {
            [file] => file
                .file_name()
                .unwrap_or(file.as_os_str())
                .to_string_lossy()
                .into_owned(),
            _ => win.tr("Files", "Файли").into(),
        },
    }
}

/// How wide a text is, in the measure of the items.
fn width(font: impl Fn(&theme::Theme) -> HFONT, text: &str) -> i32 {
    controls::themed(|t, dpi, _| {
        let wide = crate::ink::measure(font(t), text).map_or(0, |(w, _)| w);
        (wide * 96 + dpi as i32 - 1) / dpi as i32
    })
}

/// The beginning of a text that stands on one line with its name.
fn brief(name: &str, text: &str) -> String {
    let free = WIDE - 36 - 12 - 10 - 4 - width(|t| t.body, name);
    let fits = |text: &str| width(|t| t.note, text) <= free;
    let text = line(text);
    if fits(&text) {
        return text;
    }
    let ends: Vec<_> = text.char_indices().map(|(at, _)| at).collect();
    let count = ends.partition_point(|&end| fits(&format!("{}…", &text[..end])));
    format!("{}…", text[..ends[count.saturating_sub(1)]].trim_end())
}

/// Without the letters that nobody reads here, and whether some are missing.
fn shown(text: &str) -> (String, bool) {
    // The words of a drawing end with a line feed alone.
    let text = text.trim_end().replace("\r\n", "\n");
    match text.char_indices().nth(LETTERS) {
        Some((end, _)) => (format!("{}…", &text[..end]), true),
        None => (text, false),
    }
}

/// «1 240 characters · 12 lines».
fn measure(win: &Window, text: &str, cut: bool) -> String {
    let count = |n: usize, en, uk| {
        let word = win.noun(n as u64, en, uk);
        format!("{n} {word}")
    };
    let letters = count(
        text.trim_end().chars().filter(|&c| c != '\r').count(),
        ["character", "characters"],
        ["символ", "символи", "символів"],
    );
    let lines = text.trim_end().lines().count();
    if cut {
        return format!("{letters} · {}", win.tr("the beginning", "початок"));
    }
    match lines {
        0 | 1 => letters,
        _ => format!(
            "{letters} · {}",
            count(lines, ["line", "lines"], ["рядок", "рядки", "рядків"])
        ),
    }
}

impl Whole {
    /// The page, and the picture that is still to be read.
    pub fn new(win: &Window, copied: &Copied, small: Option<Art>) -> (Self, Option<Source>) {
        let words = |text: &str| {
            let (text, cut) = shown(text);
            let wide = win.px(WIDE - 2 * INNER);
            let high = controls::themed(|t, _, _| {
                crate::ink::paragraph_height(t.body, &text, wide, win.px(LINE))
            });
            (Body::Words(text, high.unwrap_or(win.px(LINE))), cut)
        };
        let size = |(w, h): (u32, u32)| format!("{w} × {h}");
        let (ways, code) = match &copied.content {
            Content::Text(text, _) if let Some(known) = color(text) => (ways(known).into(), None),
            Content::Text(text, _) => {
                let link = site(text).and_then(|_| code(win, text.trim()));
                (ways::of(win, text), link)
            }
            _ => Default::default(),
        };
        let (body, detail, source) = match &copied.content {
            Content::Text(text, _) if color(text).is_some() => {
                (Body::Color(small), win.tr("Color", "Колір").into(), None)
            }
            Content::Text(text, _) => {
                let (body, cut) = words(text);
                (body, measure(win, text, cut), None)
            }
            Content::Picture(picture) => (
                Body::Picture(small, picture.size),
                size(picture.size),
                Some(Source::Png(picture.png.clone())),
            ),
            Content::Files(files, Some(picture)) if files.len() == 1 => (
                Body::Picture(small, picture.source),
                size(picture.source),
                Some(Source::File(files[0].clone())),
            ),
            Content::Files(files, _) => {
                let names: Vec<_> = files.iter().map(|f| f.display().to_string()).collect();
                let count = win.noun(
                    files.len() as u64,
                    ["file", "files"],
                    ["файл", "файли", "файлів"],
                );
                (
                    words(&names.join("\n")).0,
                    format!("{} {count}", files.len()),
                    None,
                )
            }
        };
        let page = Self {
            id: copied.id,
            body,
            ways,
            code,
            detail,
            waits: source.is_some(),
            offset: 0,
            most: 0,
        };
        (page, source)
    }

    pub fn enlarge(&mut self, picture: &Bitmap) {
        if let (Body::Picture(art, _), Some(large)) =
            (&mut self.body, crate::surface::Surface::from_image(picture))
        {
            *art = Some(Art(Rc::new(large)));
        }
    }

    #[cfg(test)]
    pub fn picture(&self) -> Option<(i32, i32)> {
        match &self.body {
            Body::Picture(art, _) => art.as_ref().map(|art| art.0.size()),
            _ => None,
        }
    }

    /// False when there is nothing more in this direction.
    pub fn scroll(&mut self, by: i32) -> bool {
        let to = (self.offset + by).clamp(0, self.most);
        std::mem::replace(&mut self.offset, to) != to
    }

    /// The way of the keyboard through the text.
    pub fn step(key: VIRTUAL_KEY) -> Option<i32> {
        Some(match key {
            VK_UP => -LINE,
            VK_DOWN => LINE,
            VK_PRIOR => -12 * LINE,
            VK_NEXT => 12 * LINE,
            VK_HOME => i32::MIN / 2,
            VK_END => i32::MAX / 2,
            _ => return None,
        })
    }

    /// The color or the text in one of its ways.
    pub fn way(&self, id: u16) -> Option<&str> {
        Some(&self.ways.get(usize::from(id.checked_sub(WAY)?))?.1)
    }

    /// As high as the list before it, or higher when there is more to show.
    pub fn render(
        &mut self,
        win: &Window,
        panel: &mut Panel,
        copied: &Copied,
        (least, highest): (i32, i32),
        focus: u16,
        keyboard: bool,
    ) -> Result<()> {
        let back = win.tr("Back · Esc", "Назад · Esc");
        // A long name of a file ends before what is opposite to it.
        let wide = width(|t| t.small, &self.detail) + 4;
        let end = WIDTH - 20 - wide;
        let mut v = vec![
            Item::label([8, 12, 32, 32], Style::Glyph(17), "\u{e76b}").button(BACK, back),
            Item::label(
                [47, 17, end - 14 - 47, 22],
                Style::Heading,
                title(win, copied),
            ),
            Item::label([end, 19, wide, 18], Style::Hint(true), &self.detail),
        ];
        let logical = |px: i32| (px * 96 + win.dpi() as i32 - 1) / win.dpi() as i32;
        // The code has its name below it.
        let below = self.code.as_ref().map_or(0, |(_, side)| 24 + side + 28);
        let need = match &self.body {
            Body::Words(_, high) => logical(*high) + 2 * INNER + below,
            Body::Picture(_, (w, h)) => {
                // Not larger than it is on the screen.
                let wide = i64::from(WIDE - 2 * MAT).min(i64::from(logical(*w as i32)).max(1));
                let high = wide * i64::from(*h) / i64::from((*w).max(1));
                high.min(i64::from(highest)) as i32 + 2 * MAT
            }
            Body::Color(..) => 0,
        };
        let rows = match self.ways.len() as i32 {
            0 => 0,
            count => ROW * count + 8,
        };
        let height = (FROM + need + rows + BELOW).clamp(least, highest);
        let room = height - FROM - BELOW - rows;
        if !matches!(self.body, Body::Color(..)) {
            v.push(Item::label([12, FROM, WIDE, room], Style::Plate, ""));
        }
        match &self.body {
            Body::Color(art) => {
                let mut whole = Item::label([12, FROM, WIDE, room], Style::Shot, "");
                whole.art = art.clone();
                v.push(whole);
            }
            Body::Words(text, high) => {
                let inside = room - 2 * INNER - below;
                if let Some((art, side)) = &self.code {
                    let name = win.tr(
                        "Point a phone at it to open the link",
                        "Наведіть телефон, щоб відкрити посилання",
                    );
                    let wide = width(|t| t.small, name) + 4;
                    // In the middle of what the address leaves free.
                    let top = FROM + INNER + logical(*high).min(inside);
                    let free = FROM + room - INNER - top - side - 28;
                    let place = [12 + (WIDE - side) / 2, top + free / 2, *side, *side];
                    let mut code = Item::label(place, Style::Shot, "");
                    code.art = Some(art.clone());
                    v.push(code);
                    let place = [12 + (WIDE - wide) / 2, place[1] + side + 10, wide, 18];
                    v.push(Item::label(place, Style::Hint(false), name));
                }
                self.most = (logical(*high) - inside).max(0);
                self.offset = self.offset.min(self.most);
                let place = [12 + INNER, FROM + INNER, WIDE - 2 * INNER, inside];
                v.push(Item::label(place, Style::Prose(self.offset), text.clone()));
                if self.most > 0 {
                    let track = room - 12;
                    let long = (track * inside / logical(*high)).max(size::THUMB);
                    let top = FROM + 6 + (track - long) * self.offset / self.most;
                    let thumb = [12 + WIDE - 7, top, size::SCROLL, long];
                    v.push(Item::label(thumb, Style::Thumb, ""));
                }
            }
            Body::Picture(art, (w, h)) => {
                let (w, h) = (f64::from((*w).max(1)), f64::from((*h).max(1)));
                let (wide, high) = (f64::from(logical(w as i32)), f64::from(logical(h as i32)));
                let (across, down) = (WIDE - 2 * MAT, room - 2 * MAT);
                let part = (f64::from(across) / wide)
                    .min(f64::from(down) / high)
                    .min(1.0);
                let side = |full: f64| ((full * part).round() as i32).max(24);
                let (wide, high) = (side(wide).min(across), side(high).min(down));
                let place = [12 + (WIDE - wide) / 2, FROM + (room - high) / 2, wide, high];
                let mut picture = Item::label(place, Style::Shot, "");
                picture.art = art.clone();
                v.push(picture);
            }
        }
        for (n, (name, value)) in (0..).zip(&self.ways) {
            let y = FROM + room + 8 + ROW * i32::from(n);
            let icon = Style::Listed("\u{e77f}");
            let mut row = Item::label([12, y, WIDE, ROW - 2], icon, *name);
            row.detail = brief(name, value);
            let paste = win.tr("Paste", "Вставити");
            let spoken = format!("{paste} · {name} · {}", row.detail);
            v.push(row.button(WAY + n, spoken));
        }
        let y = height - 44;
        let mut x = 12;
        let mut push = |id, mark, text: &str| {
            let wide = controls::command_width(text, true);
            v.push(Item::label([x, y, wide, 32], Style::Plain(mark), text).button(id, text));
            x += wide + size::FRAMES;
        };
        push(PASTE, "\u{e77f}", win.tr("Paste", "Вставити"));
        match &copied.content {
            Content::Text(text, _) if site(text).is_some() => {
                push(OTHER, "\u{e71b}", win.tr("Open link", "Відкрити"))
            }
            Content::Text(_, looks) if !looks.is_empty() => {
                push(OTHER, "\u{e8d2}", win.tr("Only the text", "Лише текст"))
            }
            Content::Picture(_) => push(OTHER, above::SIGN, win.tr("Keep above", "Поверх вікон")),
            _ => {}
        }
        let (mark, pin) = match copied.pinned {
            true => ("\u{e77a}", win.tr("Unpin", "Відкріпити")),
            false => ("\u{e718}", win.tr("Pin", "Закріпити")),
        };
        let remove = win.tr("Remove from the list · Del", "Вилучити зі списку · Del");
        let draw = win.tr("Draw on it", "Малювати на ньому");
        let draw = (DRAW, marks::SIGN, draw);
        let draws = matches!(copied.content, Content::Picture(_)).then_some(draw);
        let ends = [(PIN, mark, pin), (REMOVE, "\u{e74d}", remove)];
        let ends: Vec<_> = draws.into_iter().chain(ends).collect();
        for (n, (id, mark, name)) in (1..).zip(&ends) {
            let (id, name) = (*id, *name);
            let x = WIDTH - 44 - size::MARKS * (ends.len() as i32 - n);
            v.push(Item::label([x, y, 32, 32], Style::Tool(16), *mark).button(id, name));
        }
        let focus = match v.iter().any(|item| item.id == focus) {
            true => focus,
            false => PASTE,
        };
        panel.update(win, (WIDTH, height), v, focus, keyboard)
    }

    pub fn order(panel: &Panel) -> Vec<u16> {
        let ways = [BACK, WAY, WAY + 1, WAY + 2];
        let mut order = [&ways[..], &[PASTE, OTHER, DRAW, PIN, REMOVE]].concat();
        order.retain(|&id| panel.contains(id));
        order
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_text_is_cut_between_two_letters() {
        assert_eq!(shown("a\r\nb\r\n"), ("a\nb".into(), false));
        let long = "ї".repeat(LETTERS + 1);
        let (text, cut) = shown(&long);
        assert!(cut && text.chars().count() == LETTERS + 1 && text.ends_with('…'));
    }
}
