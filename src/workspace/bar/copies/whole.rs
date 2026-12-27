//! One copied thing as a whole, on a page of its own in the panel.
use super::*;
use std::path::PathBuf;

pub(super) const BACK: u16 = flyout::FIRST_ID + 200;
pub(super) const PASTE: u16 = BACK + 1;
/// Opens the link, pastes a text without its look, or keeps a picture above
/// all windows.
pub(super) const OTHER: u16 = BACK + 2;
pub(super) const PIN: u16 = BACK + 3;
pub(super) const REMOVE: u16 = BACK + 4;
/// The ways to write a color. A click pastes one.
pub(super) const WAY: u16 = BACK + 5;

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
/// The longer side of a picture, enough for a large scale.
const EDGE: u32 = 1200;

/// What the page shows of it.
enum Body {
    /// The words and their height in lines of the screen.
    Words(String, i32),
    /// A picture and its size in pixels. The small one of the list stands in
    /// for it until a worker has read it.
    Picture(Option<Art>, (u32, u32)),
    /// A color and the ways to write it.
    Color(Option<Art>, [(&'static str, String); 3]),
}

pub(super) struct Whole {
    pub id: u32,
    body: Body,
    detail: String,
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

/// The same color as other programs want it.
fn ways([r, g, b]: [u8; 3]) -> [(&'static str, String); 3] {
    let [x, y, z] = [r, g, b].map(|c| f32::from(c) / 255.0);
    let (most, least) = (x.max(y).max(z), x.min(y).min(z));
    let (light, wide) = ((most + least) / 2.0, most - least);
    let full = match wide {
        0.0 => 0.0,
        _ => wide / (1.0 - (2.0 * light - 1.0).abs()),
    };
    let turn = match wide {
        0.0 => 0.0,
        _ if most == x => ((y - z) / wide).rem_euclid(6.0),
        _ if most == y => (z - x) / wide + 2.0,
        _ => (x - y) / wide + 4.0,
    };
    let (turn, full, light) = (turn * 60.0, full * 100.0, light * 100.0);
    [
        ("HEX", format!("#{r:02x}{g:02x}{b:02x}")),
        ("RGB", format!("rgb({r}, {g}, {b})")),
        ("HSL", format!("hsl({turn:.0}, {full:.0}%, {light:.0}%)")),
    ]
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
        let (body, detail, source) = match &copied.content {
            Content::Text(text, _) if let Some(known) = color(text) => (
                Body::Color(small, ways(known)),
                win.tr("Color", "Колір").into(),
                None,
            ),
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
            detail,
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

    /// The color in one of its ways.
    pub fn way(&self, id: u16) -> Option<&str> {
        match &self.body {
            Body::Color(_, ways) => Some(&ways.get(usize::from(id.checked_sub(WAY)?))?.1),
            _ => None,
        }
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
        let wide = controls::small_width(&self.detail).unwrap_or(100) + 4;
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
        let need = match &self.body {
            Body::Words(_, high) => logical(*high) + 2 * INNER,
            Body::Picture(_, (w, h)) => {
                // Not larger than it is on the screen.
                let wide = i64::from(WIDE - 2 * MAT).min(i64::from(logical(*w as i32)).max(1));
                let high = wide * i64::from(*h) / i64::from((*w).max(1));
                high.min(i64::from(highest)) as i32 + 2 * MAT
            }
            Body::Color(..) => 0,
        };
        let height = (FROM + need + BELOW).clamp(least, highest);
        let room = height - FROM - BELOW;
        if !matches!(self.body, Body::Color(..)) {
            v.push(Item::label([12, FROM, WIDE, room], Style::Plate, ""));
        }
        match &self.body {
            Body::Color(art, ways) => {
                let rows = ROW * ways.len() as i32;
                let mut whole = Item::label([12, FROM, WIDE, room - rows - 8], Style::Shot, "");
                whole.art = art.clone();
                v.push(whole);
                let from = FROM + room - rows;
                for (n, (name, value)) in (0..).zip(ways) {
                    let place = [12, from + ROW * i32::from(n), WIDE, ROW - 2];
                    let mut row = Item::label(place, Style::Listed("\u{e77f}"), *name);
                    row.detail = value.clone();
                    let paste = win.tr("Paste", "Вставити");
                    v.push(row.button(WAY + n, format!("{paste} {value}")));
                }
            }
            Body::Words(text, high) => {
                let inside = room - 2 * INNER;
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
        let ends = [(PIN, mark, pin), (REMOVE, "\u{e74d}", remove)];
        for (n, (id, mark, name)) in (0..).zip(ends) {
            let x = WIDTH - 44 - size::MARKS * (1 - n);
            v.push(Item::label([x, y, 32, 32], Style::Tool(16), mark).button(id, name));
        }
        let focus = match v.iter().any(|item| item.id == focus) {
            true => focus,
            false => PASTE,
        };
        panel.update(win, (WIDTH, height), v, focus, keyboard)
    }

    pub fn order(panel: &Panel) -> Vec<u16> {
        let mut order = vec![BACK, WAY, WAY + 1, WAY + 2, PASTE, OTHER, PIN, REMOVE];
        order.retain(|&id| panel.contains(id));
        order
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_color_is_written_in_three_ways() {
        let all = |rgb| ways(rgb).map(|(_, value)| value).join(" ");
        assert_eq!(
            all([138, 124, 255]),
            "#8a7cff rgb(138, 124, 255) hsl(246, 100%, 74%)"
        );
        assert_eq!(all([255; 3]), "#ffffff rgb(255, 255, 255) hsl(0, 0%, 100%)");
        assert!(all([255, 0, 128]).ends_with("hsl(330, 100%, 50%)"));
        assert!(all([0, 128, 0]).ends_with("hsl(120, 100%, 25%)"));
    }

    #[test]
    fn a_long_text_is_cut_between_two_letters() {
        assert_eq!(shown("a\r\nb\r\n"), ("a\nb".into(), false));
        let long = "ї".repeat(LETTERS + 1);
        let (text, cut) = shown(&long);
        assert!(cut && text.chars().count() == LETTERS + 1 && text.ends_with('…'));
    }
}
