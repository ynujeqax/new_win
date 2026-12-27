//! What was copied, for Win + V. It lives in the memory of the bar and ends
//! with it. Only what the person pins is written, encrypted for this Windows
//! user. What a program marks as secret never comes in.
use super::*;
use new_win::{
    native::{local::image, shots},
    storage::{PrivateStore, Saved, Shared},
};
use std::{io, sync::Arc, time::SystemTime};

/// Without what is pinned.
const MOST: usize = 40;
/// The bytes of one text. Only a shorter one keeps its look, because a program
/// has to write a page for a large table every time somebody asks for it.
const TEXT: usize = 1 << 20;
const LOOK: usize = 1 << 18;
/// The bytes of one picture, which is a PNG file here, and of everything.
const PICTURE: usize = 24 << 20;
const ALL: usize = 48 << 20;
const FILES: usize = 1000;
/// The longer side of a small picture.
const SMALL: u32 = 96;
const PINS: usize = 50;

#[derive(Clone, Debug)]
pub enum Content {
    /// The words, and how a page or a document wrote them.
    Text(String, Vec<(Look, Arc<[u8]>)>),
    /// With a small picture of the first one, if it is a picture.
    Files(Vec<PathBuf>, Option<Arc<image::Bitmap>>),
    Picture(Picture),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Html,
    Rtf,
}

#[derive(Clone, Debug)]
pub struct Picture {
    pub png: Arc<[u8]>,
    pub size: (u32, u32),
    /// For the list.
    pub small: Option<Arc<image::Bitmap>>,
}

/// The look is no part of it: the same words are the same thing, and so are the
/// same files.
impl PartialEq for Content {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Text(a, _), Self::Text(b, _)) => a == b,
            (Self::Files(a, _), Self::Files(b, _)) => a == b,
            (Self::Picture(a), Self::Picture(b)) => a.png == b.png,
            _ => false,
        }
    }
}

impl Look {
    const ALL: [Self; 2] = [Self::Html, Self::Rtf];

    fn format(self) -> u32 {
        let name = match self {
            Self::Html => w!("HTML Format"),
            Self::Rtf => w!("Rich Text Format"),
        };
        unsafe { RegisterClipboardFormatW(name) }
    }
}

impl Content {
    /// Not for the thread of a window: the picture can be large.
    pub fn files(files: Vec<PathBuf>) -> Self {
        let first = files.first();
        let small = first.and_then(|file| image::small(file, SMALL).ok());
        Self::Files(files, small.map(Arc::new))
    }

    fn found(&self, words: &str) -> bool {
        match self {
            Self::Text(text, _) => text.to_lowercase().contains(words),
            Self::Files(files, _) => files.iter().any(|file| {
                let name = file.file_name().unwrap_or(file.as_os_str());
                name.to_string_lossy().to_lowercase().contains(words)
            }),
            Self::Picture(_) => false,
        }
    }

    fn bytes(&self) -> usize {
        match self {
            Self::Text(text, looks) => {
                text.len() + looks.iter().map(|(_, look)| look.len()).sum::<usize>()
            }
            Self::Files(files, _) => files.iter().map(|file| file.as_os_str().len()).sum(),
            Self::Picture(picture) => picture.png.len(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Copied {
    /// Stays the same while the thing moves in the list.
    pub id: u32,
    pub content: Content,
    /// Seconds since 1970, or 0 for one of an earlier day that was pinned.
    pub at: u64,
    pub pinned: bool,
}

#[derive(Default)]
pub struct List {
    /// The newest first.
    all: Vec<Copied>,
    next: u32,
}

impl List {
    pub fn with(pins: Pins) -> Self {
        let mut list = Self::default();
        for content in pins.0.into_iter().rev() {
            list.insert(content, 0, true);
        }
        list
    }

    fn insert(&mut self, content: Content, at: u64, pinned: bool) -> u32 {
        self.next += 1;
        let id = self.next;
        self.all.insert(
            0,
            Copied {
                id,
                content,
                at,
                pinned,
            },
        );
        id
    }

    /// What is copied again only goes up.
    pub fn add(&mut self, content: Content) -> u32 {
        let known = self.all.iter().position(|one| one.content == content);
        let pinned = known.is_some_and(|n| self.all.remove(n).pinned);
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
        let id = self.insert(content, now.map_or(0, |now| now.as_secs()), pinned);
        self.shorten();
        id
    }

    fn shorten(&mut self) {
        let (mut count, mut bytes) = (0, 0);
        self.all.retain(|one| {
            let size = one.content.bytes();
            let stays = one.pinned || count < MOST && bytes + size <= ALL;
            if stays {
                count += usize::from(!one.pinned);
                bytes += size;
            }
            stays
        });
    }

    pub fn get(&self, id: u32) -> Option<&Copied> {
        self.all.iter().find(|one| one.id == id)
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// Everything with these words, what is pinned first. Pictures have none.
    pub fn find(&self, words: &str) -> Vec<&Copied> {
        let words = words.trim().to_lowercase();
        let all = self.all.iter();
        let mut found: Vec<_> = all
            .filter(|one| words.is_empty() || one.content.found(&words))
            .collect();
        found.sort_by_key(|one| !one.pinned);
        found
    }

    pub fn has_loose(&self) -> bool {
        self.all.iter().any(|one| !one.pinned)
    }

    /// False when there are too many already.
    pub fn pin(&mut self, id: u32, on: bool) -> bool {
        if on && self.all.iter().filter(|one| one.pinned).count() >= PINS {
            return false;
        }
        if let Some(one) = self.all.iter_mut().find(|one| one.id == id) {
            one.pinned = on;
        }
        self.shorten();
        true
    }

    pub fn remove(&mut self, id: u32) {
        self.all.retain(|one| one.id != id);
    }

    /// What is pinned stays.
    pub fn clear(&mut self) {
        self.all.retain(|one| one.pinned);
    }
}

/// The pinned texts and files, for the next start. A pinned picture lasts only
/// as long as the bar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pins(Vec<Content>);

impl Pins {
    /// One change at a time, so that a list which could not be read before
    /// loses nothing.
    pub fn set(&mut self, content: &Content, on: bool) {
        self.0.retain(|one| one != content);
        let kept = match content {
            Content::Text(text, _) => Content::Text(text.clone(), Vec::new()),
            Content::Files(files, _) => Content::Files(files.clone(), None),
            Content::Picture(_) => return,
        };
        if on {
            self.0.insert(0, kept);
            self.0.truncate(PINS);
        }
    }

    /// The file keeps no pictures. Not for the thread of a window.
    pub fn pictured(self) -> Self {
        let again = |content| match content {
            Content::Files(files, None) => Content::files(files),
            content => content,
        };
        Self(self.0.into_iter().map(again).collect())
    }

    /// Made-up things for the pictures of a test build, in the same words.
    /// The path of a file `screen.png` stands for the picture in it.
    #[cfg(feature = "test-profile")]
    pub fn invented(file: &Path) -> List {
        let pins = std::fs::read(file).and_then(|bytes| decode(&bytes));
        let mut list = List::default();
        for content in pins.unwrap_or_default().pictured().0.into_iter().rev() {
            list.add(match &content {
                Content::Files(files, _) if files[0].ends_with("screen.png") => {
                    let png = std::fs::read(&files[0]).ok().and_then(picture);
                    png.map_or(content, Content::Picture)
                }
                _ => content,
            });
        }
        list
    }
}

pub type Store = Shared<Pins>;

impl Saved for Pins {
    const FILE: PrivateStore<Self> = PrivateStore {
        name: "copied.v1",
        lock: "copied.lock",
        limit: 16 * 1024 * 1024,
        encode,
        decode,
    };
}

fn escape(text: &str) -> String {
    let text = text.replace('\\', r"\\").replace('\t', r"\t");
    text.replace('\r', r"\r").replace('\n', r"\n")
}

fn unescape(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next()? {
                '\\' => '\\',
                't' => '\t',
                'r' => '\r',
                'n' => '\n',
                _ => return None,
            },
            c => c,
        });
    }
    Some(out)
}

/// A line for each: its kind and its parts. A path that is no Unicode is left
/// out.
fn encode(pins: &Pins) -> String {
    let mut out = String::from("1\n");
    for content in &pins.0 {
        match content {
            Content::Text(text, _) => out += &format!("T\t{}\n", escape(text)),
            Content::Files(files, _) => {
                let names: Option<Vec<_>> = files.iter().map(|f| f.to_str().map(escape)).collect();
                if let Some(names) = names {
                    out += &format!("F\t{}\n", names.join("\t"));
                }
            }
            Content::Picture(_) => {}
        }
    }
    out
}

fn decode(bytes: &[u8]) -> io::Result<Pins> {
    let broken = || io::Error::from(io::ErrorKind::InvalidData);
    let text = std::str::from_utf8(bytes).map_err(|_| broken())?;
    let mut lines = text.lines();
    if lines.next() != Some("1") {
        return Err(broken());
    }
    let pins = lines.map(|line| {
        let (kind, rest) = line.split_once('\t')?;
        match kind {
            "T" => Some(Content::Text(unescape(rest)?, Vec::new())),
            "F" => {
                let files = rest.split('\t').map(|name| {
                    let path = PathBuf::from(unescape(name)?);
                    path.is_absolute().then_some(path)
                });
                Some(Content::Files(files.collect::<Option<_>>()?, None))
            }
            _ => None,
        }
    });
    let pins: Vec<_> = pins.collect::<Option<_>>().ok_or_else(broken)?;
    if pins.len() > PINS {
        return Err(broken());
    }
    Ok(Pins(pins))
}

/// Programs that hold passwords mark them for every program that watches the
/// clipboard. Windows itself follows the first two marks, and older programs
/// know only the third.
fn secret(has: impl Fn(PCWSTR) -> bool, says: impl Fn(PCWSTR) -> Option<u32>) -> bool {
    has(w!("ExcludeClipboardContentFromMonitorProcessing"))
        || says(w!("CanIncludeInClipboardHistory")) == Some(0)
        || has(w!("Clipboard Viewer Ignore"))
}

/// What the open clipboard has in this format, unless it is longer.
unsafe fn short(format: u32, most: usize) -> Option<Vec<u8>> {
    unsafe {
        IsClipboardFormatAvailable(format).ok()?;
        let block = HGLOBAL(GetClipboardData(format).ok()?.0);
        if GlobalSize(block) > most {
            return None;
        }
        bytes(format).ok()
    }
}

/// `None` for what is secret, empty, too large or of no known kind. The second
/// is true for a picture of the screen. Not for the thread of a window: a large
/// picture takes a while. Without `all` only a picture is read.
pub fn read(owner: HWND, all: bool) -> Result<Option<(Content, bool)>> {
    let opened = Opened::new(owner)?;
    let id = |name| unsafe { RegisterClipboardFormatW(name) };
    let has = |name| unsafe { IsClipboardFormatAvailable(id(name)) }.is_ok();
    let says = |name| {
        let number = unsafe { short(id(name), 64) }?;
        Some(u32::from_le_bytes(*number.first_chunk()?))
    };
    if secret(has, says) {
        return Ok(None);
    }
    let there = |format| unsafe { IsClipboardFormatAvailable(format) }.is_ok();
    let words = there(CF_UNICODETEXT.0.into());
    let pixels = there(png_format()) || there(CF_DIB.0.into());
    let files = match has_files() {
        true => unsafe {
            let files = GetClipboardData(CF_HDROP.0.into())?;
            Some(dropped_files(HDROP(files.0)))
        },
        false => None,
    };
    // Windows copies a picture of the screen as a file too.
    let screen = pixels
        && !words
        && match files.as_deref() {
            None => shots::fresh(None),
            Some([file]) => shots::fresh(Some(file)),
            Some(_) => false,
        };
    if !all && (words || files.is_some() && !screen) {
        return Ok(None);
    }
    if let Some(files) = files.filter(|_| !screen) {
        // Other programs can have it while the picture is made smaller.
        drop(opened);
        let fits = (1..=FILES).contains(&files.len());
        return Ok(fits.then(|| (Content::files(files), false)));
    }
    let text = unsafe { short(CF_UNICODETEXT.0.into(), TEXT) }.map(|text| super::words(&text));
    if let Some(text) = text.filter(|text| !text.trim().is_empty()) {
        let look = |look: Look| {
            let bytes = unsafe { short(look.format(), LOOK) }?;
            Some((look, bytes.into()))
        };
        let looks = match text.len() < LOOK / 4 {
            true => Look::ALL.into_iter().filter_map(look).collect(),
            false => Vec::new(),
        };
        return Ok(Some((Content::Text(text, looks), false)));
    }
    let png = unsafe { short(png_format(), PICTURE) };
    let dib = match png {
        Some(_) => None,
        None => unsafe { short(CF_DIB.0.into(), 8 * PICTURE) },
    };
    drop(opened);
    let png = png.or_else(|| image::png(&dib?).ok());
    let png = png.filter(|png| png.len() <= PICTURE);
    let picture = png.and_then(picture).map(Content::Picture);
    Ok(picture.map(|picture| (picture, screen)))
}

/// The size comes from the head of the file.
pub fn picture(png: Vec<u8>) -> Option<Picture> {
    let number = |at: usize| Some(u32::from_be_bytes(*png.get(at..)?.first_chunk()?));
    let size = (number(16)?, number(20)?);
    let whole = png.starts_with(b"\x89PNG\r\n\x1a\n") && size.0 > 0 && size.1 > 0;
    whole.then(|| Picture {
        small: image::of_png(&png, SMALL).ok().map(Arc::new),
        png: png.into(),
        size,
    })
}

/// Puts it back, with its look unless only the words are wanted.
pub fn write(owner: HWND, content: &Content, plain: bool) -> Result<()> {
    match content {
        Content::Files(files, _) => {
            let files: Vec<_> = files.iter().map(PathBuf::as_path).collect();
            copy_files(owner, &files, false)
        }
        Content::Text(text, looks) => {
            let units = text.encode_utf16().chain([0]);
            let units: Vec<u8> = units.flat_map(u16::to_le_bytes).collect();
            let mut blocks = vec![(CF_UNICODETEXT.0.into(), Block::new(&units)?)];
            for (look, bytes) in looks.iter().filter(|_| !plain) {
                blocks.push((look.format(), Block::new(bytes)?));
            }
            put(owner, blocks)
        }
        Content::Picture(picture) => {
            let dib = image::dib_of_png(&picture.png).map_err(|_| Error::empty())?;
            put(
                owner,
                vec![
                    (png_format(), Block::new(&picture.png)?),
                    (CF_DIB.0.into(), Block::new(&dib)?),
                ],
            )
        }
    }
}

/// Windows tells this window about every change from now on, or no more.
pub fn follow(window: HWND, on: bool) -> bool {
    unsafe {
        match on {
            true => AddClipboardFormatListener(window),
            false => RemoveClipboardFormatListener(window),
        }
    }
    .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Content {
        Content::Text(text.into(), Vec::new())
    }
    fn shown(list: &List, words: &str) -> Vec<String> {
        let name = |one: &Copied| match &one.content {
            Content::Text(text, _) => text.clone(),
            Content::Files(files, _) => files[0].display().to_string(),
            Content::Picture(picture) => format!("{:?}", picture.size),
        };
        list.find(words).into_iter().map(name).collect()
    }

    #[test]
    fn the_same_thing_goes_up_and_what_is_pinned_stays_first() {
        let mut list = List::default();
        let one = list.add(text("Один"));
        list.add(text("two"));
        let three = list.add(Content::Files(vec![r"C:\Тека\Три.txt".into()], None));
        assert!(list.pin(one, true));
        assert_eq!(shown(&list, ""), ["Один", r"C:\Тека\Три.txt", "two"]);
        assert_eq!(shown(&list, " ТРИ "), [r"C:\Тека\Три.txt"]);
        assert_eq!(shown(&list, "тека"), Vec::<String>::new(), "only the name");
        list.add(text("two"));
        assert_eq!(shown(&list, ""), ["Один", "two", r"C:\Тека\Три.txt"]);
        // Copied again, it is still pinned.
        let again = list.add(text("Один"));
        assert!(list.get(again).unwrap().pinned && list.get(one).is_none());
        list.remove(three);
        list.clear();
        assert_eq!(shown(&list, ""), ["Один"]);
        list.pin(again, false);
        list.clear();
        assert!(list.is_empty());
    }

    #[test]
    fn old_things_leave_first_and_pictures_have_a_limit_of_their_own() {
        let mut list = List::default();
        let kept = list.add(text("kept"));
        list.pin(kept, true);
        for n in 0..MOST + 5 {
            list.add(text(&n.to_string()));
        }
        let left = shown(&list, "");
        assert_eq!(
            (left.len(), &*left[0], &*left[MOST]),
            (MOST + 1, "kept", "5")
        );
        let large = |n: u8| {
            let png = vec![n; ALL / 2 - 200].into();
            let (size, small) = ((n.into(), 1), None);
            Content::Picture(Picture { png, size, small })
        };
        for n in 1..=3 {
            list.add(large(n));
        }
        let left = shown(&list, "");
        assert_eq!(left[1..4], ["(3, 1)", "(2, 1)", "44"]);
    }

    #[test]
    fn a_pinned_text_comes_back_word_for_word() {
        let mut pins = Pins::default();
        let look = vec![(Look::Html, b"<b>".to_vec().into())];
        let hard = "a\tb\\n\r\nв\\";
        let files = vec![PathBuf::from(r"C:\Тека\t.txt"), PathBuf::from(r"D:\n")];
        pins.set(&text("left"), true);
        pins.set(&Content::Files(files, None), true);
        pins.set(&Content::Text(hard.into(), look), true);
        pins.set(&text(hard), true);
        pins.set(&text("left"), false);
        let again = decode(encode(&pins).as_bytes()).unwrap();
        assert_eq!(again, pins);
        assert_eq!(shown(&List::with(again), ""), [hard, r"C:\Тека\t.txt"]);
        for broken in ["", "2\n", "1\nT", "1\nT\ta\\", "1\nF\trelative", "1\nX\ta"] {
            assert!(decode(broken.as_bytes()).is_err(), "{broken:?}");
        }
    }

    /// What another program finds or does. Windows Forms stands for all of
    /// them: its formats are those of documents and browsers.
    fn other(script: &str) -> String {
        const START: &str = "$ErrorActionPreference = 'Stop'; \
            Add-Type -AssemblyName System.Windows.Forms, System.Drawing; \
            $C = [Windows.Forms.Clipboard]; $T = [Windows.Forms.TextDataFormat]; \
            function Put($d) { $o = [Windows.Forms.DataObject]::new(); \
                foreach ($k in $d.Keys) { $o.SetData($k, $d[$k]) }; \
                $C::SetDataObject($o, $true, 10, 50) }; \
            function Number($n) { , [IO.MemoryStream]::new([byte[]]($n, 0, 0, 0)) }; ";
        let mut run = std::process::Command::new("powershell");
        let run = run.args(["-NoProfile", "-STA", "-Command"]);
        let done = run.arg(format!("{START}{script}")).output().unwrap();
        let wrong = String::from_utf8_lossy(&done.stderr);
        assert!(done.status.success(), "{script}: {wrong}");
        String::from_utf8_lossy(&done.stdout).trim().to_owned()
    }

    /// The window goes at once: nobody would answer other programs for it.
    fn with_owner<T>(act: impl FnOnce(HWND) -> Result<T>) -> T {
        use windows::Win32::UI::WindowsAndMessaging::*;
        let style = WINDOW_STYLE::default();
        let owner = unsafe {
            let parent = Some(HWND_MESSAGE);
            let class = w!("STATIC");
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class,
                None,
                style,
                0,
                0,
                0,
                0,
                parent,
                None,
                None,
                None,
            )
        };
        let owner = owner.unwrap();
        let done = act(owner);
        unsafe { DestroyWindow(owner) }.unwrap();
        done.unwrap()
    }

    #[test]
    #[ignore = "needs a window station of its own, with a clipboard that nobody uses"]
    fn other_programs_and_this_one_understand_each_other() {
        assert!(super::super::allowed(), "this is the clipboard of the user");
        let read = || with_owner(|owner| read(owner, true)).map(|(content, _)| content);
        let put = |content: &Content, plain| with_owner(|owner| write(owner, content, plain));

        // Words with a look: a bold second word.
        other(
            r"Put @{ 'UnicodeText' = 'two wörds';
                'Rich Text Format' = '{\rtf1\ansi two \b w\''f6rds\b0}';
                'HTML Format' = '<b>two</b>' }",
        );
        let words = read().unwrap();
        let Content::Text(text, looks) = &words else {
            panic!("{words:?}");
        };
        let kinds: Vec<_> = looks.iter().map(|(look, _)| *look).collect();
        assert_eq!((&**text, &*kinds), ("two wörds", &Look::ALL[..]));
        let bold = "$r = [Windows.Forms.RichTextBox]::new(); [void]$r.Handle; \
            $r.Paste(); $r.Select(4, 5); [int[]][char[]]$r.SelectedText -join ' '; \
            $r.SelectionFont.Bold; $C::ContainsText($T::Html)";
        let lines = |said: String| said.lines().map(str::to_owned).collect::<Vec<_>>();
        put(&words, false);
        assert_eq!(lines(other(bold)), ["119 246 114 100 115", "True", "True"]);
        put(&words, true);
        assert_eq!(
            lines(other(bold)),
            ["119 246 114 100 115", "False", "False"]
        );

        // Passwords.
        for mark in [
            "'ExcludeClipboardContentFromMonitorProcessing' = (Number 1)",
            "'CanIncludeInClipboardHistory' = (Number 0)",
        ] {
            other(&format!("Put @{{ 'UnicodeText' = 'secret'; {mark} }}"));
            assert!(read().is_none(), "{mark}");
            assert_eq!(
                other("$C::GetText()"),
                "secret",
                "only the list is without it"
            );
        }

        // Files, copied and cut, in both directions.
        let files = [r"C:\Windows\explorer.exe", r"C:\Windows\Media"].map(PathBuf::from);
        let list = "$l = [Collections.Specialized.StringCollection]::new(); \
            [void]$l.AddRange([string[]]('C:\\Windows\\explorer.exe', 'C:\\Windows\\Media')); ";
        other(&format!("{list} $C::SetFileDropList($l)"));
        assert_eq!(read(), Some(Content::Files(files.to_vec(), None)));
        let found = with_owner(super::super::read_files);
        assert_eq!(found, (files.to_vec(), false));
        other(&format!(
            "{list} $o = [Windows.Forms.DataObject]::new(); $o.SetFileDropList($l); \
                $o.SetData('Preferred DropEffect', (Number 2)); $C::SetDataObject($o, $true)"
        ));
        assert_eq!(with_owner(super::super::read_files), (files.to_vec(), true));
        let seen = "$C::GetFileDropList() -join '|'; \
            $C::GetDataObject().GetData('Preferred DropEffect').ReadByte()";
        let names = r"C:\Windows\explorer.exe|C:\Windows\Media";
        put(&Content::Files(files.to_vec(), None), false);
        assert_eq!(lines(other(seen)), [names, "5"]);
        let paths = files.each_ref().map(PathBuf::as_path);
        with_owner(|owner| super::super::copy_files(owner, &paths, true));
        assert_eq!(lines(other(seen)), [names, "2"]);

        // A picture, and one that is half clear.
        other(
            "$b = [Drawing.Bitmap]::new(40, 24); $g = [Drawing.Graphics]::FromImage($b); \
                $g.Clear([Drawing.Color]::Coral); $C::SetImage($b)",
        );
        let coral = read().unwrap();
        let Content::Picture(one) = &coral else {
            panic!("{coral:?}");
        };
        assert_eq!(one.size, (40, 24));
        let pixel = "$i = $C::GetImage(); \"$($i.Width) $($i.Height) $($i.GetPixel(9, 9).Name)\"";
        put(&coral, false);
        assert_eq!(other(pixel), "40 24 ffff7f50");
        let clear = image::Bitmap {
            source: (2, 1),
            width: 2,
            height: 1,
            pixels: vec![0, 0, 128, 128, 255, 255, 255, 255],
        };
        let clear = Content::Picture(picture(image::png_of(&clear).unwrap()).unwrap());
        put(&clear, false);
        let png = "$i = [Drawing.Bitmap]::new($C::GetDataObject().GetData('PNG')); \
            \"$($i.GetPixel(0, 0).Name) $($i.GetPixel(1, 0).Name)\"";
        assert_eq!(other(png), "80ff0000 ffffffff");
        assert_eq!(read(), Some(clear));

        // Cleared, there is nothing for anybody.
        let before = super::super::sequence();
        with_owner(|owner| {
            super::super::clear(owner);
            Ok(())
        });
        assert_ne!(super::super::sequence(), before);
        assert_eq!(other("$C::GetDataObject().GetFormats().Count"), "0");
        assert!(read().is_none());
    }

    #[test]
    fn a_marked_password_is_never_read() {
        let named = |a: PCWSTR, b: &str| unsafe { a.to_string() }.unwrap() == b;
        let has = |mark: &'static str| move |name| named(name, mark);
        let none = |_| None;
        assert!(!secret(has("HTML Format"), none));
        assert!(secret(
            has("ExcludeClipboardContentFromMonitorProcessing"),
            none
        ));
        assert!(secret(has("Clipboard Viewer Ignore"), none));
        let says = |n| move |name| named(name, "CanIncludeInClipboardHistory").then_some(n);
        assert!(secret(has(""), says(0)));
        assert!(!secret(has(""), says(1)));
    }

    #[test]
    fn a_picture_knows_its_size_and_becomes_a_small_one() {
        // Two pixels: red and half clear blue, from the bottom row up.
        let mut dib: Vec<u8> = Vec::new();
        for value in [40u32, 2, 1, 32 << 16 | 1, 0, 8, 0, 0, 0, 0] {
            dib.extend(value.to_le_bytes());
        }
        dib.extend([0, 0, 255, 255, 255, 0, 0, 255]);
        let picture = picture(image::png(&dib).unwrap()).unwrap();
        assert_eq!(picture.size, (2, 1));
        let small = picture.small.as_ref().unwrap();
        assert_eq!((small.width, small.height), (2, 1));
        let back = image::dib_of_png(&picture.png).unwrap();
        assert_eq!(back[..16], dib[..16]);
        assert_eq!(back[40..], dib[40..]);
        assert!(super::picture(b"GIF89a".to_vec()).is_none());
    }

    #[test]
    fn a_copied_picture_file_has_a_small_picture_also_after_a_restart() -> io::Result<()> {
        let folder = std::env::temp_dir().join(format!("new_win-copied-{}", std::process::id()));
        std::fs::create_dir_all(&folder)?;
        let (file, words) = (folder.join("photo.bmp"), folder.join("b.txt"));
        // One white pixel.
        let mut bmp = b"BM".to_vec();
        for value in [
            58u32,
            0,
            54,
            40,
            1,
            1,
            24 << 16 | 1,
            0,
            4,
            0,
            0,
            0,
            0,
            u32::MAX,
        ] {
            bmp.extend(value.to_le_bytes());
        }
        std::fs::write(&file, bmp)?;
        std::fs::write(&words, "text")?;
        let small = |content: &Content| match content {
            Content::Files(_, small) => small.as_ref().map(|small| (small.width, small.height)),
            _ => None,
        };
        let copied = Content::files(vec![file.clone(), words.clone()]);
        assert_eq!(small(&copied), Some((1, 1)));
        assert_eq!(small(&Content::files(vec![words, file.clone()])), None);
        let mut pins = Pins::default();
        pins.set(&copied, true);
        let again = decode(encode(&pins).as_bytes())?;
        assert_eq!(small(&again.0[0]), None);
        let again = again.pictured();
        assert_eq!(small(&again.0[0]), Some((1, 1)));
        assert_eq!(again.0[0], copied, "a picture makes no other thing");
        // A file that has gone since is only a name.
        std::fs::remove_dir_all(&folder)?;
        assert_eq!(small(&Content::files(vec![file])), None);
        Ok(())
    }
}
