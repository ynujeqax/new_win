//! The commands that a program offers in its jump list, such as a private
//! window of a browser. Windows keeps them in one file for each program and has
//! no call to read them, so an unknown or damaged file simply offers nothing.
//! Documents in the same file are passed over, because Windows has a call for
//! the recent ones. Nothing is written.
use super::*;
use crate::native::{
    run,
    tasks::{AppKey, pins::Pin},
};
use windows::{
    Win32::{
        Foundation::{HWND, PROPERTYKEY},
        System::Com::{
            CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistStream, IStream,
            StructuredStorage::PropVariantToStringAlloc,
        },
        UI::Shell::{
            ADLT_RECENT, ApplicationDocumentLists, Common::IObjectArray, IApplicationDocumentLists,
            PropertiesSystem::IPropertyStore,
        },
    },
    core::{GUID, HSTRING, Interface},
};

const TITLE: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9),
    pid: 2,
};
/// As many as Windows shows itself.
const MOST: usize = 10;
/// Recent files leave room for the commands.
const RECENT: u32 = 6;
const LIMIT: u64 = 1024 * 1024;
const FOOTER: u32 = 0xbabf_fbab;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub title: String,
    pub file: PathBuf,
    pub arguments: String,
    pub folder: String,
}

impl Offer {
    pub fn run(&self) -> Result<()> {
        let _sta = Apartment::enter()?;
        if !on_a_drive(&self.file) || !self.file.is_file() {
            return Err(ERROR_FILE_NOT_FOUND.into());
        }
        let folder = PathBuf::from(run::expanded(&self.folder)?);
        let own = self.file.parent().unwrap_or(&self.file);
        let folder = if on_a_drive(&folder) { &folder } else { own };
        run::execute(
            HWND::default(),
            &HSTRING::from(self.file.as_path()),
            &HSTRING::from(run::expanded(&self.arguments)?),
            &HSTRING::from(folder),
            false,
        )
    }
}

/// What the card of a program on the bar shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct About {
    /// The name of the program. Empty when Windows does not know it.
    pub name: String,
    /// Its own file. Programs from packages have none.
    pub file: Option<PathBuf>,
    pub recent: Vec<PathBuf>,
    pub offers: Vec<Offer>,
}

/// The entry of the program comes first. A window can carry an ID of its own.
pub fn about(app: &AppKey, pin: Option<&Pin>, window: Option<HWND>) -> About {
    let Ok(_sta) = Apartment::enter() else {
        return About::default();
    };
    let found = match pin.filter(|pin| !pin.id.is_empty()) {
        Some(pin) => Some(pin.clone()),
        None => window
            .and_then(|window| super::pin(window, app.clone()))
            .or_else(|| pin.cloned()),
    };
    let ids: Vec<_> = found
        .iter()
        .map(|pin| pin.id.clone())
        .chain(window.and_then(window_app_id))
        .filter(|id| !id.is_empty())
        .collect();
    let folder = folder();
    let offers = ids.iter().filter_map(|id| {
        let name = format!("{:x}.customDestinations-ms", hash(id));
        let mut found = load(&folder.as_ref()?.join(name))?;
        // An update can leave commands of a version that is gone.
        found.retain(|offer| offer.file.is_file());
        Some(found)
    });
    let file = super::opener(app).map(|(file, _)| file);
    let recent = ids.iter().filter_map(|id| recent(id));
    About {
        offers: offers
            .into_iter()
            .find(|v| !v.is_empty())
            .unwrap_or_default(),
        // Without its file the program cannot be asked to open them.
        recent: file
            .as_ref()
            .and_then(|_| recent.into_iter().find(|v| !v.is_empty()))
            .unwrap_or_default(),
        file,
        name: found.map(|pin| pin.name).unwrap_or_default(),
    }
}

/// Empty while Windows does not remember opened files.
fn recent(id: &str) -> Option<Vec<PathBuf>> {
    unsafe {
        let lists: IApplicationDocumentLists =
            CoCreateInstance(&ApplicationDocumentLists, None, CLSCTX_INPROC_SERVER).ok()?;
        lists.SetAppID(&HSTRING::from(id)).ok()?;
        let found: IObjectArray = lists.GetList(ADLT_RECENT, RECENT).ok()?;
        let path = |n| {
            let item: IShellItem = found.GetAt(n).ok()?;
            let path = take_string(item.GetDisplayName(SIGDN_FILESYSPATH).ok()?).ok()?;
            let path = PathBuf::from(path);
            (on_a_drive(&path) && path.is_file()).then_some(path)
        };
        Some((0..found.GetCount().ok()?).filter_map(path).collect())
    }
}

fn folder() -> Option<PathBuf> {
    let recent = unsafe { SHGetKnownFolderPath(&FOLDERID_Recent, KF_FLAG_DEFAULT, None) }.ok()?;
    let recent = unsafe { take_string(recent) }.ok()?;
    Some(PathBuf::from(recent).join("CustomDestinations"))
}

/// The name of the file: CRC-64 of the ID in capital letters.
fn hash(id: &str) -> u64 {
    let bytes = id.to_uppercase();
    let bytes = bytes.encode_utf16().flat_map(u16::to_le_bytes);
    bytes.fold(u64::MAX, |crc, byte| {
        (0..8).fold(crc ^ u64::from(byte), |crc, _| {
            (crc >> 1)
                ^ if crc & 1 == 1 {
                    0x92c6_4265_d321_39a4
                } else {
                    0
                }
        })
    })
}

fn load(file: &std::path::Path) -> Option<Vec<Offer>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    let file = std::fs::File::open(file).ok()?;
    file.take(LIMIT + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= LIMIT).then(|| read(&bytes))?
}

fn number(stream: &IStream) -> Option<u32> {
    let mut bytes = [0; 4];
    fill(stream, &mut bytes)?;
    Some(u32::from_le_bytes(bytes))
}

fn fill(stream: &IStream, bytes: &mut [u8]) -> Option<()> {
    let (size, mut read) = (bytes.len() as u32, 0);
    let done = unsafe { stream.Read(bytes.as_mut_ptr().cast(), size, Some(&mut read)) };
    (done.is_ok() && read == size).then_some(())
}

/// All or nothing, because one wrong length makes the rest meaningless.
fn read(bytes: &[u8]) -> Option<Vec<Offer>> {
    let stream = unsafe { SHCreateMemStream(Some(bytes)) }?;
    let mut found = Vec::new();
    if number(&stream)? != 2 {
        return None;
    }
    let categories = number(&stream)?;
    number(&stream)?;
    for _ in 0..categories {
        let kind = number(&stream)?;
        match kind {
            // Documents under a heading of the program.
            0 => {
                let mut length = [0; 2];
                fill(&stream, &mut length)?;
                fill(
                    &stream,
                    &mut vec![0; usize::from(u16::from_le_bytes(length)) * 2],
                )?;
            }
            // A list that Windows keeps, only its number is here.
            1 => {
                number(&stream)?;
            }
            2 => {}
            _ => return None,
        }
        if kind != 1 {
            for _ in 0..number(&stream)? {
                let link = link(&stream)?;
                if kind == 2 && found.len() < MOST {
                    found.extend(offer(&link));
                }
            }
        }
        if number(&stream)? != FOOTER {
            return None;
        }
    }
    Some(found)
}

fn link(stream: &IStream) -> Option<IShellLinkW> {
    let mut class = [0; 16];
    fill(stream, &mut class)?;
    // Nothing else may be created from the content of a file.
    if GUID::from_values(
        u32::from_le_bytes(class[..4].try_into().ok()?),
        u16::from_le_bytes(class[4..6].try_into().ok()?),
        u16::from_le_bytes(class[6..8].try_into().ok()?),
        class[8..].try_into().ok()?,
    ) != ShellLink
    {
        return None;
    }
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistStream>().ok()?.Load(stream).ok()?;
        Some(link)
    }
}

/// The place of a name such as "@C:\app\text.dll,-5", with its variables
/// replaced. The file is opened to read the name, so it must be on a drive. A
/// name such as "@{Package?ms-resource://text}" has a package in this place,
/// but a path there would be opened too.
fn reference(title: &str) -> Option<String> {
    let title = run::expanded(title).ok()?;
    let place = title.strip_prefix('@')?;
    let own = match place.strip_prefix('{') {
        Some(package) => {
            let name = package.split_once('?')?.0;
            let allowed = |c: char| c.is_ascii_alphanumeric() || "._-~".contains(c);
            !name.is_empty() && name.chars().all(allowed)
        }
        None => on_a_drive(place.as_ref()),
    };
    own.then_some(title)
}

/// None for a line between commands and for a link without a program.
fn offer(link: &IShellLinkW) -> Option<Offer> {
    let text = |buffer: &[u16]| {
        let end = buffer.iter().position(|&c| c == 0)?;
        String::from_utf16(&buffer[..end]).ok()
    };
    let mut buffer = [0; 4096];
    unsafe {
        let store: IPropertyStore = link.cast().ok()?;
        let value = store.GetValue(&TITLE).ok()?;
        let mut title = take_string(PropVariantToStringAlloc(&value).ok()?)
            .ok()?
            .into_string()
            .ok()?;
        if title.starts_with('@') {
            // The name lies in a file of the program, in the language of Windows.
            SHLoadIndirectString(&HSTRING::from(reference(&title)?), &mut buffer, None).ok()?;
            title = text(&buffer)?;
        }
        title.retain(|c| !c.is_control());
        link.GetPath(&mut buffer, std::ptr::null_mut(), 0).ok()?;
        let file = PathBuf::from(text(&buffer)?);
        link.GetArguments(&mut buffer).ok()?;
        let arguments = text(&buffer)?;
        link.GetWorkingDirectory(&mut buffer).ok()?;
        let folder = text(&buffer)?;
        (!title.trim().is_empty() && on_a_drive(&file)).then_some(Offer {
            title,
            file,
            arguments,
            folder,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::{
        Win32::System::Com::{STREAM_SEEK_SET, StructuredStorage::InitPropVariantFromStringVector},
        core::PCWSTR,
    };

    /// A link as programs write it. Without a title it is a line.
    fn saved(title: Option<&str>, file: &str) -> Vec<u8> {
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.SetPath(&HSTRING::from(file)).unwrap();
            link.SetArguments(windows::core::w!("--private")).unwrap();
            if let Some(title) = title {
                let store: IPropertyStore = link.cast().unwrap();
                let title = HSTRING::from(title);
                let value = InitPropVariantFromStringVector(Some(&[PCWSTR(title.as_ptr())]));
                store.SetValue(&TITLE, &value.unwrap()).unwrap();
                store.Commit().unwrap();
            }
            let stream = SHCreateMemStream(None).unwrap();
            let persist: IPersistStream = link.cast().unwrap();
            persist.Save(&stream, true).unwrap();
            let mut size = 0;
            stream
                .Seek(
                    0,
                    windows::Win32::System::Com::STREAM_SEEK_CUR,
                    Some(&mut size),
                )
                .unwrap();
            stream.Seek(0, STREAM_SEEK_SET, None).unwrap();
            let mut data = vec![0; size as usize];
            fill(&stream, &mut data).unwrap();
            let class = 0x01140200_00000000_c0000000_00000046_u128.to_be_bytes();
            [class.to_vec(), data].concat()
        }
    }

    fn numbers(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    #[test]
    fn only_commands_are_read_and_a_damaged_file_offers_nothing() {
        let _sta = Apartment::enter().unwrap();
        // Known names of the files of Explorer and Notepad.
        assert_eq!(hash("Microsoft.Windows.Explorer"), 0xf01b_4d95_cf55_d32a);
        let notepad = r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\Notepad.exe";
        assert_eq!(hash(notepad), 0x9b9c_dc69_c1c2_4e2b);

        let program = r"C:\no such folder\test.exe";
        let file = [
            numbers(&[2, 3, 0]),
            // A heading with one document, then a list of Windows.
            [numbers(&[0]), vec![1, 0, b'A', 0], numbers(&[1])].concat(),
            saved(Some("Secret.txt"), program),
            numbers(&[FOOTER, 1, u32::MAX, FOOTER, 2, 4]),
            saved(Some("New private window"), program),
            saved(None, program),
            saved(Some("Remote"), r"\\server\share\test.exe"),
            saved(Some("Last"), program),
            numbers(&[FOOTER]),
        ]
        .concat();
        let found = read(&file).unwrap();
        let titles: Vec<_> = found.iter().map(|offer| &*offer.title).collect();
        assert_eq!(titles, ["New private window", "Last"]);
        assert_eq!(found[0].file, PathBuf::from(program));
        assert_eq!(found[0].arguments, "--private");
        assert!(found[0].run().is_err(), "the program is gone");

        for end in 0..file.len() {
            assert_eq!(read(&file[..end]), None, "{end}");
        }
        let class = file.windows(4).position(|w| w == [1, 0x14, 2, 0]).unwrap();
        let mut other = file.clone();
        other[class] = 2;
        assert_eq!(read(&other), None, "not a link");
    }

    #[test]
    fn a_name_is_never_read_from_a_server() {
        for title in [
            r"@C:\app\text.dll,-5",
            r"@%SystemRoot%\system32\shell32.dll,-22",
            "@{Demo.App_1.0.0.0_x64__abc123?ms-resource://Demo.App/text}",
        ] {
            let found = reference(title).unwrap();
            assert!(found.starts_with('@') && !found.contains('%'), "{title}");
        }
        // A variable can hold any text, also the start of such a path.
        unsafe { std::env::set_var("NEW_WIN_TEST_PLACE", r"\\server\share") };
        for title in [
            r"@\\server\share\text.dll,-1",
            "@//server/share/text.dll,-1",
            r"@\\?\UNC\server\share\text.dll,-1",
            r"@\\.\UNC\server\share\text.dll,-1",
            r"@\??\UNC\server\share\text.dll,-1",
            r"@%NEW_WIN_TEST_PLACE%\text.dll,-1",
            r"@{\\server\share\resources.pri?ms-resource://text}",
            "@{%NEW_WIN_TEST_PLACE%?ms-resource://text}",
            r"@{C:\app\resources.pri}",
            "@{?ms-resource://text}",
            "@text.dll,-1",
            r"@ \\server\share\text.dll,-1",
            "@",
        ] {
            assert_eq!(reference(title), None, "{title}");
        }
    }

    /// Only reads. Names of programs are private, so it prints numbers.
    #[test]
    #[ignore = "reads the jump lists of the user"]
    fn live_programs_offer_their_commands() {
        let _sta = Apartment::enter().unwrap();
        let folder = folder().unwrap();
        let (mut lists, mut all, mut present) = (0, 0, 0);
        for app in scan().unwrap().apps {
            let file = folder.join(format!("{:x}.customDestinations-ms", hash(&app.id)));
            if !file.exists() {
                continue;
            }
            let found = load(&file).expect("a file that can be read");
            lists += 1;
            all += found.len();
            present += found.iter().filter(|offer| offer.file.is_file()).count();
        }
        println!("{lists} lists, {all} commands, {present} with an existing program");
    }
}
