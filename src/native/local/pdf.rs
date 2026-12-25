//! One page of a document at a time, drawn by the PDF reader of Windows.
//! Every page opens the file again, so nothing holds it between two pages.
use super::{image::Picture, *};
use crate::{native::shell::Apartment, start::paths::Item};
use std::os::windows::fs::FileExt;
use windows::{
    Data::Pdf::{PdfDocument, PdfPageRenderOptions},
    Storage::Streams::{DataReader, InMemoryRandomAccessStream},
    core::GUID,
};

/// The longest side of a drawn page in pixels, about 250 dpi for A4.
// shortcut: a page enlarged beyond this gets soft, draw the visible part
// again if that gets noticed.
const EDGE: f32 = 3000.;
/// The same for the small picture of the first page.
const COVER: f32 = image::THUMBNAIL_EDGE as f32;
/// The encoder that packs nothing. The bytes only travel inside the process.
const BMP: GUID = GUID::from_u128(0x69be8bb4_d66d_47c8_865a_ed1589433782);
const WRONG_PASSWORD: i32 = 0x8007_052B_u32 as i32;

#[derive(Debug)]
pub struct Page {
    pub picture: Picture,
    /// Counted from zero.
    pub index: u32,
    pub count: u32,
    /// Width and height in millimetres.
    pub paper: (f32, f32),
    pub version: Option<String>,
}

pub fn supported(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
}

/// Windows refuses to open the document without a password.
pub fn locked(error: &io::Error) -> bool {
    error.raw_os_error() == Some(WRONG_PASSWORD)
}

/// A page after the last one gives the last one.
pub fn page(item: &Item, index: u32, cancelled: impl Fn() -> bool) -> io::Result<Page> {
    read_item(item, |file| draw(file, index, EDGE, &cancelled))
}

/// The first page, small.
pub fn cover(item: &Item, cancelled: impl Fn() -> bool) -> io::Result<Page> {
    read_item(item, |file| draw(file, 0, COVER, &cancelled))
}

fn draw(file: &File, index: u32, edge: f32, cancelled: &impl Fn() -> bool) -> io::Result<Page> {
    let original = file.metadata()?;
    let mut head = [0; 1024];
    let read = file.seek_read(&mut head, 0)?;
    let version = version(&head[..read]).ok_or(io::ErrorKind::InvalidData)?;
    let _apartment = Apartment::enter()?;
    let opening = PdfDocument::LoadFromStreamAsync(&stream::open(file)?)?;
    settle(|| Ok(opening.Status()?.0), cancelled)?;
    let document = opening.GetResults()?;
    let count = document.PageCount()?;
    let index = index.min(count.checked_sub(1).ok_or(io::ErrorKind::InvalidData)?);
    let page = document.GetPage(index)?;
    // Units of 1/96 inch.
    let size = page.Size()?;
    let longest = size.Width.max(size.Height);
    if !(size.Width > 0. && size.Height > 0. && longest.is_finite()) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let pixels = |side: f32| (side * edge / longest).round().max(1.) as u32;
    let options = PdfPageRenderOptions::new()?;
    options.SetDestinationWidth(pixels(size.Width))?;
    options.SetDestinationHeight(pixels(size.Height))?;
    options.SetIsIgnoringHighContrast(true)?;
    options.SetBitmapEncoderId(BMP)?;
    let output = InMemoryRandomAccessStream::new()?;
    let drawing = page.RenderWithOptionsToStreamAsync(&output, &options)?;
    settle(|| Ok(drawing.Status()?.0), cancelled)?;
    drawing.GetResults()?;
    let length = u32::try_from(output.Size()?).map_err(|_| io::ErrorKind::InvalidData)?;
    let reader = DataReader::CreateDataReader(&output.GetInputStreamAt(0)?)?;
    let loading = reader.LoadAsync(length)?;
    settle(|| Ok(loading.Status()?.0), cancelled)?;
    let mut bytes = vec![0; loading.GetResults()? as usize];
    reader.ReadBytes(&mut bytes)?;
    let actual = |side: f32| side.round().max(1.) as u32;
    let picture = Picture::drawn(
        &bytes,
        (actual(size.Width), actual(size.Height)),
        &original,
        cancelled,
    )?;
    let current = file.metadata()?;
    if original.len() != current.len() || original.modified().ok() != current.modified().ok() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let paper = |side: f32| side / 96. * 25.4;
    Ok(Page {
        picture,
        index,
        count,
        paper: (paper(size.Width), paper(size.Height)),
        version: Some(version).filter(|v| !v.is_empty()),
    })
}

/// Waits here instead of in the operation, which could not be left early.
pub(super) fn settle(
    status: impl Fn() -> io::Result<i32>,
    cancelled: &impl Fn() -> bool,
) -> io::Result<()> {
    // Zero is "started". The results of the others tell success from failure.
    while status()? == 0 {
        image::check_cancelled(cancelled)?;
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

/// "1.7" from the first line. Nothing when this is not a PDF file, empty when
/// the number makes no sense.
fn version(head: &[u8]) -> Option<String> {
    const SIGN: &[u8] = b"%PDF-";
    let at = head.windows(SIGN.len()).position(|w| w == SIGN)?;
    let text: String = head[at + SIGN.len()..]
        .iter()
        .take(3)
        .map(|b| char::from(*b))
        .collect();
    let good = matches!(text.as_bytes(), [a, b'.', b] if a.is_ascii_digit() && b.is_ascii_digit());
    Some(if good { text } else { String::new() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::start::paths::Query;

    /// Every page has its own size and one dark square in its lower left corner.
    fn document(sizes: &[(u32, u32)]) -> Vec<u8> {
        let kids: Vec<_> = (0..sizes.len())
            .map(|n| format!("{} 0 R", 3 + n * 2))
            .collect();
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            format!(
                "<< /Type /Pages /Kids [{}] /Count {} >>",
                kids.join(" "),
                sizes.len()
            ),
        ];
        for (n, (w, h)) in sizes.iter().enumerate() {
            let content = "0 0 0 rg 0 0 50 50 re f";
            objects.push(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Contents {} 0 R >>",
                4 + n * 2
            ));
            objects.push(format!(
                "<< /Length {} >>\nstream\n{content}\nendstream",
                content.len()
            ));
        }
        let mut out = "%PDF-1.7\n".to_owned();
        let mut places = Vec::new();
        for (n, object) in objects.iter().enumerate() {
            places.push(out.len());
            out += &format!("{} 0 obj\n{object}\nendobj\n", n + 1);
        }
        let table = out.len();
        out += &format!("xref\n0 {}\n0000000000 65535 f \n", places.len() + 1);
        for place in &places {
            out += &format!("{place:010} 00000 n \n");
        }
        out += &format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n",
            places.len() + 1
        );
        out.into_bytes()
    }

    #[test]
    fn pages_are_drawn_one_by_one_and_leave_the_file_free() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-pdf-{}", std::process::id()));
        fs::create_dir(&root)?;
        let path = root.join("two.pdf");
        let item = |path: &Path| {
            let query = Query::parse(path.to_str().unwrap()).unwrap().unwrap();
            query.resolve().unwrap()
        };
        fs::write(&path, document(&[(595, 842), (400, 200)]))?;
        let first = page(&item(&path), 0, || false)?;
        assert_eq!((first.index, first.count), (0, 2));
        assert_eq!(first.version.as_deref(), Some("1.7"));
        assert!((first.paper.0 - 210.).abs() < 1. && (first.paper.1 - 297.).abs() < 1.);
        let bitmap = &first.picture.bitmap;
        assert_eq!((bitmap.source, bitmap.height), ((793, 1123), 3000));
        let at = |x: u32, y: u32| {
            let n = ((y * bitmap.width + x) * 4) as usize;
            bitmap.pixels[n..n + 4].to_vec()
        };
        assert_eq!(at(20, 2980), [0, 0, 0, 255]);
        assert_eq!(at(20, 20), [255; 4]);
        // The last page answers for every page after it.
        let last = page(&item(&path), 9, || false)?;
        assert_eq!((last.index, last.picture.bitmap.width), (1, 3000));
        let stopped = page(&item(&path), 0, || true).unwrap_err();
        assert_eq!(stopped.kind(), io::ErrorKind::Interrupted);
        fs::write(&path, b"%PDF-1.7 and nothing else")?;
        let broken = page(&item(&path), 0, || false).unwrap_err();
        assert!(!locked(&broken));
        fs::write(&path, b"plain text")?;
        assert!(page(&item(&path), 0, || false).is_err());
        fs::remove_file(&path)?;
        fs::remove_dir(root)
    }
}
