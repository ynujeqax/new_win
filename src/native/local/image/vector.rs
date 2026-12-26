//! A drawing in SVG. Direct2D draws it, but leaves out in silence what it does
//! not know. So the file is read first: what only looks unknown is written
//! again in words that Direct2D knows, and a drawing with more than that gets
//! no picture rather than a wrong one.
use super::*;
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};
use windows::{
    Win32::{
        Data::Xml::XmlLite::*,
        Foundation::S_OK,
        Graphics::{
            Direct2D::{Common::*, *},
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        },
        System::Com::IStream,
    },
    core::{Interface, PCWSTR, Result},
};
use windows_numerics::Matrix3x2;

const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_DEPTH: isize = 100;
/// Rules of a style sheet, and declarations of one element.
const MAX_RULES: usize = 2_000;
const MAX_STYLE: usize = 100;
/// Elements in all copies of parts together.
const MAX_COPIES: usize = 1_000_000;
/// What the style sheet adds to all elements together.
const MAX_ADDED: usize = 4 * MAX_BYTES;
/// Letters of classes that are compared with all rules, about a second.
const MAX_COMPARED: usize = 1 << 29;
/// Of the names that a file gives to longer texts. Illustrator writes about ten
/// short ones. Each can stand in thousands of places.
const MAX_NAMES: usize = 4096;
/// The longest side of a full picture. A small drawing is still sharp when it
/// fills a window.
const DETAIL: (f32, f32) = (2048., 4096.);

type Pairs = Vec<(String, String)>;

#[derive(Default)]
struct Node {
    /// Empty for an element of another language, such as notes of an editor.
    name: String,
    attributes: Pairs,
    text: String,
    children: Vec<Node>,
}

impl Node {
    fn get(&self, name: &str) -> Option<&str> {
        let found = self.attributes.iter().find(|a| a.0 == name)?;
        Some(found.1.trim())
    }

    fn all<'a>(&'a self, visit: &mut impl FnMut(&'a Node)) {
        visit(self);
        self.children.iter().for_each(|child| child.all(visit));
    }
}

fn text(read: impl FnOnce(*mut PCWSTR) -> Result<()>) -> Result<String> {
    let mut text = PCWSTR::null();
    read(&mut text)?;
    Ok(unsafe { text.to_string()? })
}

/// Nothing outside of the file is ever read.
fn tree(data: &[u8]) -> io::Result<Node> {
    let mut reader: Option<IXmlReader> = None;
    let broken = || io::Error::from(io::ErrorKind::InvalidData);
    let mut open = vec![Node::default()];
    unsafe {
        let stream = SHCreateMemStream(Some(data)).ok_or(io::ErrorKind::OutOfMemory)?;
        CreateXmlReader(&IXmlReader::IID, &raw mut reader as *mut _, None)?;
        let reader = reader.ok_or_else(broken)?;
        for (name, value) in [
            (
                XmlReaderProperty_DtdProcessing,
                DtdProcessing_Parse.0 as isize,
            ),
            (XmlReaderProperty_MaxElementDepth, MAX_DEPTH),
            (XmlReaderProperty_MaxEntityExpansion, 10_000),
        ] {
            reader.SetProperty(name.0 as u32, Some(value))?;
        }
        reader.SetInput(&stream)?;
        let mut kind = XmlNodeType::default();
        loop {
            let read = reader.Read(Some(&mut kind));
            if read != S_OK {
                read.ok()?;
                break;
            }
            let mut over = kind == XmlNodeType_EndElement;
            if kind == XmlNodeType_Element {
                let space = text(|text| reader.GetNamespaceUri(text, None))?;
                let mut node = Node::default();
                if space.is_empty() || space == "http://www.w3.org/2000/svg" {
                    node.name = text(|text| reader.GetLocalName(text, None))?;
                }
                over = reader.IsEmptyElement().as_bool();
                let mut next = reader.MoveToFirstAttribute();
                while next == S_OK {
                    let mut name = text(|text| reader.GetQualifiedName(text, None))?;
                    if name == "href" {
                        name.insert_str(0, "xlink:");
                    }
                    if !name.contains(':') && name != "xmlns" || name == "xlink:href" {
                        let value = text(|text| reader.GetValue(text, None))?;
                        node.attributes.push((name, value));
                    }
                    next = reader.MoveToNextAttribute();
                }
                next.ok()?;
                // Where a link leads is not drawn.
                if node.name == "a" {
                    node.attributes.retain(|(name, _)| name != "xlink:href");
                }
                open.push(node);
            } else if kind == XmlNodeType_DocumentType {
                if text(|text| reader.GetValue(text, None))?.len() > MAX_NAMES {
                    return Err(broken());
                }
            } else if [XmlNodeType_Text, XmlNodeType_CDATA].contains(&kind)
                && let Some(node) = open.last_mut()
            {
                node.text += &text(|text| reader.GetValue(text, None))?;
            }
            if over {
                let done = open.pop().ok_or_else(broken)?;
                open.last_mut().ok_or_else(broken)?.children.push(done);
            }
        }
    }
    let root = open.pop().and_then(|mut all| all.children.pop());
    root.filter(|root| open.is_empty() && root.name == "svg")
        .ok_or_else(broken)
}

/// `a: b; c: d`, where a later one of the same name wins.
fn declarations(text: &str, all: &mut Pairs) {
    for part in text.split(';') {
        if let Some((name, value)) = part.split_once(':') {
            let name = name.trim().to_ascii_lowercase();
            let value = value.trim().trim_end_matches("!important").trim_end();
            // The same colour for better displays, after the usual one.
            if value.starts_with("color(") || all.len() == MAX_STYLE {
                continue;
            }
            all.retain(|old| old.0 != name);
            all.push((name, value.into()));
        }
    }
}

/// The rules of the style sheets: what they are for, and the declarations.
/// None for a sheet that needs more than names of elements, classes and ids.
fn rules(root: &Node) -> Option<Vec<(String, Rc<str>)>> {
    let mut sheet = String::new();
    root.all(&mut |node| {
        if node.name == "style" {
            sheet += &node.text;
        }
    });
    let (mut plain, mut rest) = (String::new(), &*sheet);
    while let Some((before, comment)) = rest.split_once("/*") {
        plain += before;
        rest = comment.split_once("*/")?.1;
    }
    plain += rest;
    let mut rules = Vec::new();
    for rule in plain.split_inclusive('}').filter(|r| !r.trim().is_empty()) {
        let (names, body) = rule.trim().strip_suffix('}')?.split_once('{')?;
        let body: Rc<str> = body.into();
        for name in names.split(',').map(str::trim) {
            let plain = name.strip_prefix(['.', '#']).unwrap_or(name);
            let known = |c: char| c.is_alphanumeric() || "-_".contains(c);
            if plain.is_empty() || !plain.chars().all(known) || rules.len() == MAX_RULES {
                return None;
            }
            rules.push((name.into(), body.clone()));
        }
    }
    // An id is stronger than a class, and a class than an element.
    rules.sort_by_key(|rule: &(String, _)| match rule.0.as_bytes()[0] {
        b'#' => 2,
        b'.' => 1,
        _ => 0,
    });
    Some(rules)
}

/// The number of pixels of `24`, `24px` or `1.5in`. None for a share.
fn pixels(length: &str) -> Option<f32> {
    let digits = length.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let unit = match &length[digits.len()..] {
        "" | "px" => 1.,
        "pt" => 96. / 72.,
        "pc" => 16.,
        "mm" => 96. / 25.4,
        "cm" => 96. / 2.54,
        "in" => 96.,
        _ => return None,
    };
    let length = digits.trim_end().parse::<f32>().ok()? * unit;
    (length.is_finite() && length > 0.).then_some(length)
}

fn size(root: &Node) -> Option<(f32, f32)> {
    let view = root.get("viewBox").and_then(|view| {
        let all = view.split([',', ' ', '\t', '\n', '\r']);
        let all: Option<Vec<_>> = (all.filter(|v| !v.is_empty()))
            .map(|v| v.parse::<f32>().ok())
            .collect();
        match all?[..] {
            [_, _, w, h] if w > 0. && h > 0. && w.is_finite() && h.is_finite() => Some((w, h)),
            _ => None,
        }
    });
    let side = |name| root.get(name).and_then(pixels);
    match (side("width"), side("height"), view) {
        (Some(w), Some(h), _) => Some((w, h)),
        (Some(w), None, Some((a, b))) => Some((w, w * b / a)),
        (None, Some(h), Some((a, b))) => Some((h * a / b, h)),
        (.., view) => view,
    }
}

struct Writer {
    out: String,
    rules: Vec<(String, Rc<str>)>,
    /// How much of the rules was read for the elements so far.
    added: usize,
    compared: usize,
    /// Ids of parts that are left out.
    missing: HashSet<String>,
    /// How many elements a copy of a part has. None for one with copies in it:
    /// a few steps of that could make millions.
    whole: HashMap<String, Option<usize>>,
    copied: usize,
    /// It writes a shape that cuts others.
    cuts: bool,
}

/// The colours that Direct2D knows. It would paint others black.
fn colour(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    match value.strip_prefix('#') {
        Some(hex) => matches!(hex.len(), 3 | 6),
        None if value.starts_with("url(") => true,
        None if value.starts_with("rgb(") => value.contains(','),
        None => value.chars().all(|c| c.is_ascii_alphabetic()),
    }
}

/// The same in a word that Direct2D knows.
fn known(value: &str) -> &str {
    match value {
        "transparent" => "none",
        _ => value,
    }
}

/// `2em` and other lengths that depend on more than the drawing.
fn relative(value: &str) -> bool {
    let digits = value.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let unit = &value[digits.len()..];
    digits.ends_with(|c: char| c.is_ascii_digit() || c == '.')
        && matches!(unit, "em" | "rem" | "ex" | "ch" | "vw" | "vh")
}

impl Writer {
    /// None when the picture would be wrong.
    fn write(&mut self, node: &Node, root: bool) -> Option<()> {
        let name = match &*node.name {
            "svg" if root => "svg",
            "a" | "switch" => "g",
            "g" | "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon"
            | "use" | "image" | "defs" | "clipPath" | "linearGradient" | "radialGradient"
            | "stop" => &node.name,
            "" | "title" | "desc" | "metadata" | "style" | "script" | "symbol" | "pattern"
            | "mask" | "filter" | "marker" | "animate" | "animateMotion" | "animateTransform"
            | "set" | "view" | "cursor" => return Some(()),
            _ => return None,
        };
        let mut style = Vec::new();
        let classes = node.get("class").unwrap_or_default();
        self.compared += self.rules.len() * (classes.len() + 8);
        if self.compared > MAX_COMPARED {
            return None;
        }
        for (to, body) in &self.rules {
            let meant = if let Some(class) = to.strip_prefix('.') {
                classes.split_whitespace().any(|c| c == class)
            } else if let Some(id) = to.strip_prefix('#') {
                node.get("id") == Some(id)
            } else {
                *to == node.name
            };
            if meant {
                self.added += body.len();
                if self.added > MAX_ADDED {
                    return None;
                }
                declarations(body, &mut style);
            }
        }
        declarations(node.get("style").unwrap_or_default(), &mut style);
        let sized = |name: &str| root && matches!(name, "width" | "height" | "x" | "y");
        let own = node.attributes.iter().filter(|(name, _)| !sized(name));
        let shown = style.iter().chain(own.clone());
        if let Some((_, value)) = shown.clone().find(|(name, _)| name == "display")
            && value == "none"
        {
            return Some(());
        }
        let cuts = self.cuts;
        self.cuts |= name == "clipPath";
        for (name, value) in shown {
            self.check(name, value)?;
        }
        if style.iter().any(|(name, _)| name == "transform") {
            return None;
        }
        if let Some(target) = node.get("xlink:href") {
            let id = target.strip_prefix('#');
            let known = match name {
                "image" => target.starts_with("data:"),
                "use" => {
                    self.copied += id.and_then(|id| *self.whole.get(id)?)?;
                    self.copied <= MAX_COPIES
                }
                _ => id.is_some(),
            };
            if !known || id.is_some_and(|id| self.missing.contains(id)) {
                return None;
            }
        }

        self.out += "<";
        self.out += name;
        if root {
            self.out += " xmlns=\"http://www.w3.org/2000/svg\" \
                 xmlns:xlink=\"http://www.w3.org/1999/xlink\"";
        }
        for (name, value) in own {
            if name != "style" && name != "class" {
                self.attribute(name, value);
            }
        }
        if !style.is_empty() {
            let style: Vec<_> = (style.iter())
                .map(|(name, value)| format!("{name}:{}", known(value)))
                .collect();
            self.attribute("style", &style.join(";"));
        }
        self.out += ">";
        // Of several versions for different programs the first plain one.
        let choice = |child: &&Node| {
            node.name != "switch"
                || child.name != "foreignObject" && child.get("requiredExtensions").is_none()
        };
        let most = if node.name == "switch" { 1 } else { usize::MAX };
        for child in node.children.iter().filter(choice).take(most) {
            self.write(child, false)?;
        }
        self.out += "</";
        self.out += name;
        self.out += ">";
        self.cuts = cuts;
        Some(())
    }

    fn check(&self, name: &str, value: &str) -> Option<()> {
        let fine = match name {
            "mask" | "filter" | "marker" | "marker-start" | "marker-mid" | "marker-end"
            | "vector-effect" => value == "none",
            // A cut in a cut in a cut takes many times longer at every step.
            "clip-path" if self.cuts => value == "none",
            "mix-blend-mode" => value == "normal",
            "fill" | "stroke" | "color" | "stop-color" if !colour(value) => false,
            "opacity" | "fill-opacity" | "stroke-opacity" | "stop-opacity" => !value.ends_with('%'),
            "id" => true,
            _ => {
                let part = value.split_once("url(").map(|(_, part)| part);
                let part = part.map(|part| part.trim_start_matches(['"', '\'', ' ']));
                part.is_none_or(|part| {
                    part.strip_prefix('#').is_some_and(|part| {
                        let id = part.split(['"', '\'', ' ', ')']).next().unwrap_or_default();
                        !self.missing.contains(id)
                    })
                }) && !relative(value)
                    && !["var(", "calc("].iter().any(|word| value.contains(word))
            }
        };
        fine.then_some(())
    }

    fn attribute(&mut self, name: &str, value: &str) {
        self.out += " ";
        self.out += name;
        self.out += "=\"";
        for c in known(value).chars() {
            match c {
                '&' => self.out += "&amp;",
                '<' => self.out += "&lt;",
                '"' => self.out += "&quot;",
                c => self.out.push(c),
            }
        }
        self.out += "\"";
    }
}

/// The drawing in the words of Direct2D, and its size.
fn plain(data: &[u8]) -> io::Result<(String, (f32, f32))> {
    if data.len() > MAX_BYTES {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let root = tree(data)?;
    let mut writer = Writer {
        out: String::with_capacity(data.len()),
        rules: rules(&root).ok_or(io::ErrorKind::Unsupported)?,
        added: 0,
        compared: 0,
        missing: HashSet::new(),
        whole: HashMap::new(),
        copied: 0,
        cuts: false,
    };
    let mut fine = true;
    root.all(&mut |node| {
        let id = node.get("id");
        let inside = |wanted: &dyn Fn(&Node) -> bool| {
            let mut found = 0;
            node.all(&mut |node| found += usize::from(wanted(node)));
            found
        };
        match &*node.name {
            "symbol" | "pattern" | "mask" | "filter" | "marker" => {
                writer.missing.extend(id.map(String::from));
            }
            // It could lead back to itself.
            "clipPath" => fine &= inside(&|n| n.name == "use") == 0,
            _ => {
                let Some(id) = id else { return };
                let plain = inside(&|n| n.name == "use") == 0;
                let size = plain.then(|| inside(&|_| true));
                // Of two parts with the same id either can be meant.
                let known = writer.whole.entry(id.into()).or_insert(size);
                *known = known.zip(size).map(|(a, b)| a.max(b));
            }
        }
    });
    let done = fine && writer.write(&root, true).is_some();
    let sides = 0.001..=MAX_SIDE as f32;
    let size = size(&root).filter(|(w, h)| done && sides.contains(&w.max(*h)));
    Ok((writer.out, size.ok_or(io::ErrorKind::Unsupported)?))
}

pub(super) fn draw(data: &[u8], room: Room) -> io::Result<Bitmap> {
    let (drawing, (w, h)) = plain(data)?;
    let source = (w.ceil().max(1.) as u32, h.ceil().max(1.) as u32);
    let longest = w.max(h).clamp(DETAIL.0, DETAIL.1);
    let scale = longest.min(room.longest(source) as f32) / w.max(h);
    let side = |side: f32| ((side * scale).round() as u32).max(1);
    let (width, height) = (side(w), side(h));
    let mut pixels = buffer((width * height * 4) as usize)?;
    unsafe {
        let stream: IStream =
            SHCreateMemStream(Some(drawing.as_bytes())).ok_or(io::ErrorKind::OutOfMemory)?;
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let format = &GUID_WICPixelFormat32bppPBGRA;
        let bitmap = factory.CreateBitmap(width, height, format, WICBitmapCacheOnDemand)?;
        let look = D2D1_RENDER_TARGET_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.,
            dpiY: 96.,
            ..Default::default()
        };
        let direct: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let target = direct.CreateWicBitmapRenderTarget(&bitmap, &look)?;
        let context: ID2D1DeviceContext5 = target.cast()?;
        let whole = D2D_SIZE_F {
            width: w,
            height: h,
        };
        let drawing = context.CreateSvgDocument(&stream, whole)?;
        context.BeginDraw();
        context.Clear(None);
        context.SetTransform(&Matrix3x2::scale(width as f32 / w, height as f32 / h));
        context.DrawSvgDocument(&drawing);
        context.EndDraw(None, None)?;
        bitmap.CopyPixels(std::ptr::null(), width * 4, &mut pixels)?;
    }
    Ok(Bitmap {
        source,
        width,
        height,
        pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square of 100 pixels with this in it, as large as itself.
    fn drawn(inside: &str) -> io::Result<Bitmap> {
        let _apartment = Apartment::enter()?;
        let start = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 100 100'";
        draw(
            format!("{start}>{inside}</svg>").as_bytes(),
            Room::Within(100),
        )
    }

    /// Blue, green, red and how opaque.
    fn at(bitmap: &Bitmap, x: usize, y: usize) -> [u8; 4] {
        bitmap.pixels.as_chunks::<4>().0[y * bitmap.width as usize + x]
    }

    #[test]
    fn a_drawing_keeps_its_style_sheet_copies_and_versions() -> io::Result<()> {
        let image = drawn(
            "<style>/* a */ rect{fill:red} .b, .c{fill:#00f} #d{fill:lime}</style>
            <rect width='20' height='20' fill='yellow'/>
            <rect class='b' x='20' width='20' height='20'/>
            <rect class='c' id='d' x='40' width='20' height='20'/>
            <rect class='c' x='60' width='20' height='20'
                style='fill: #ff0 !important; fill: color(display-p3 1 0 1)'/>
            <rect class='c' x='80' width='20' height='20' style='fill:transparent'/>
            <circle id='o' cx='10' cy='10' r='9' transform='translate(0 20)'/>
            <use href='#o' x='20' fill='red'/>
            <switch><foreignObject requiredExtensions='x'><text/></foreignObject>
                <a href='https://a.b'><path d='M40 20h20v20h-20z' fill='#fff'/></a><text>?</text></switch>",
        )?;
        let (red, black) = ([0, 0, 255, 255], [0, 0, 0, 255]);
        let row: Vec<_> = (0..5).map(|n| at(&image, 10 + 20 * n, 10)).collect();
        let (blue, lime, yellow) = ([255, 0, 0, 255], [0, 255, 0, 255], [0, 255, 255, 255]);
        assert_eq!(row, [red, blue, lime, yellow, [0; 4]]);
        let row: Vec<_> = (0..4).map(|n| at(&image, 10 + 20 * n, 30)).collect();
        // A copy takes what it does not say itself from the place where it stands.
        assert_eq!(row, [black, red, [255; 4], [0; 4]]);
        Ok(())
    }

    #[test]
    fn a_drawing_that_would_come_out_wrong_has_no_picture() {
        for inside in [
            "<text x='9' y='9'>a</text>",
            "<svg><rect width='9' height='9'/></svg>",
            "<rect width='9' height='9' filter='url(#f)'/>",
            "<filter id='f'/><rect width='9' height='9' style='filter:url(#f)'/>",
            "<pattern id='p'/><rect width='9' height='9' fill='url(\"#p\")'/>",
            "<symbol id='s'/><use href='#s'/>",
            "<use href='other.svg#s'/>",
            "<image width='9' height='9' href='http://127.0.0.1/a.png'/>",
            "<rect width='9' height='9' fill='rgba(255, 0, 0, .5)'/>",
            "<rect width='9' height='9' fill='#ff000080'/>",
            "<rect width='9' height='9' opacity='50%'/>",
            "<rect width='2em' height='9'/>",
            "<style>g rect{fill:red}</style><g><rect width='9' height='9'/></g>",
            "<style>@media print{rect{fill:red}}</style>",
            // Copies of copies grow without an end.
            "<g id='a'><rect width='9' height='9'/><use href='#a'/></g>",
            "<g id='a'><path/></g><g id='b'><use href='#a'/></g><use href='#b'/>",
            "<g id='a'><use href='#a'/></g><rect id='a' width='9' height='9'/>",
            "<rect id='a' width='9' height='9'/><g id='a'><use href='#a'/></g>",
            "<clipPath id='a'><rect style='clip-path:url(#a)' width='9' height='9'/></clipPath>",
            "<style>rect{clip-path:url(#a)}</style><clipPath id='a'><rect width='9' height='9'/></clipPath>",
            "<rect",
        ] {
            assert!(drawn(inside).is_err(), "{inside}");
        }
        // The shape itself is cut, but not by itself.
        let inside =
            "<clipPath id='a'><rect width='50' height='100' style='clip-path:none'/></clipPath>
            <g style='clip-path:url(#a)'><rect width='100' height='100'/></g>";
        let cut = drawn(inside).unwrap();
        assert_eq!(
            (at(&cut, 25, 50), at(&cut, 75, 50)),
            ([0, 0, 0, 255], [0; 4])
        );
        // What is not drawn anyway does no harm.
        let inside = "<title>a</title><defs><pattern id='p'/></defs>
            <g display='none'><text>a</text></g><rect width='100' height='100'/>";
        assert_eq!(at(&drawn(inside).unwrap(), 50, 50), [0, 0, 0, 255]);
    }

    #[test]
    fn a_small_file_does_not_become_a_large_drawing() {
        let _apartment = Apartment::enter().unwrap();
        let text = format!("x:{};", "y".repeat(1_000_000));
        let one = "<rect width='9' height='9'/>";
        let all = |inside: &str| format!("<svg viewBox='0 0 9 9'>{inside}</svg>");
        let names = (0..1999).map(|n| format!("n{n},")).collect::<String>();
        let shared = all(&format!("<style>{names}rect{{{text}}}</style>{one}"));
        assert!(plain(shared.as_bytes()).is_ok());
        let everywhere = format!("<style>rect{{{text}}}</style>{}", one.repeat(100));
        assert!(plain(all(&everywhere).as_bytes()).is_err());
        let many = format!("<style>{names}rect{{x:1}}</style>{}", "<g/>".repeat(50_000));
        assert!(plain(all(&many).as_bytes()).is_err());
        let doctype = |text: &str| format!("<!DOCTYPE svg [<!ENTITY e '{text}'>]>{}", all(one));
        assert!(plain(doctype("a").as_bytes()).is_ok());
        assert!(plain(doctype(&text).as_bytes()).is_err());
        for root in [
            "width='1e-40' viewBox='0 0 1 1e-10'",
            "viewBox='0 0 1e-9 1e-9'",
        ] {
            assert!(plain(format!("<svg {root}/>").as_bytes()).is_err());
        }
    }

    #[test]
    fn a_drawing_is_sharp_in_every_size_and_reads_nothing_else() -> io::Result<()> {
        let _apartment = Apartment::enter()?;
        let size = |root: &str, room| {
            let image = draw(format!("<svg {root}/>").as_bytes(), room)?;
            Ok::<_, io::Error>((image.source, image.width, image.height))
        };
        let full = Room::Within(MAX_SIDE);
        assert_eq!(
            size("width='24' height='12px'", full)?,
            ((24, 12), 2048, 1024)
        );
        assert_eq!(
            size(
                "width='1em' height='1em' viewBox='0,0 16 16'",
                Room::Cover(96)
            )?,
            ((16, 16), 96, 96)
        );
        assert_eq!(
            size("width='1in' viewBox='0 0 10 20'", Room::Within(96))?,
            ((96, 192), 48, 96)
        );
        for root in [
            "",
            "width='100%'",
            "viewBox='0 0 0 9'",
            "width='1e9' height='1'",
        ] {
            assert!(size(root, full).is_err(), "{root}");
        }

        let secret = std::env::temp_dir().join(format!("nw-drawing-{}", std::process::id()));
        fs::write(&secret, "red")?;
        let named = |kind: &str| {
            format!(
                "<!DOCTYPE svg SYSTEM 'http://127.0.0.1:9/svg.dtd' [<!ENTITY c {kind}>]>
                <svg viewBox='0 0 9 9'><style>rect{{fill:&c;}}</style><rect width='9' height='9'/></svg>"
            )
        };
        let own = draw(named("'red'").as_bytes(), Room::Within(9))?;
        assert_eq!(at(&own, 4, 4), [0, 0, 255, 255]);
        let outside = named(&format!("SYSTEM '{}'", secret.display()));
        let other = draw(outside.as_bytes(), Room::Within(9));
        fs::remove_file(secret)?;
        assert!(other.is_err() || other.is_ok_and(|b| at(&b, 4, 4) == [0, 0, 0, 255]));
        Ok(())
    }
}
