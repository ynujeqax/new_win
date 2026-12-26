//! Kinds of files that installed programs offer to create. Only empty files,
//! stored bytes and template files are used. Entries that would start
//! a program or load its component are left out.
use crate::native::{run, startup};
use std::{
    fs::File,
    io::{self, Write},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        Storage::FileSystem::FILE_ATTRIBUTE_NORMAL,
        System::Registry::{
            HKEY_CLASSES_ROOT, RRF_NOEXPAND, RRF_RT_ANY, RRF_SUBKEY_WOW6464KEY, RegGetValueW,
        },
        UI::Shell::{
            FOLDERID_Templates, SHFILEINFOW, SHGFI_TYPENAME, SHGFI_USEFILEATTRIBUTES,
            SHGetFileInfoW,
        },
    },
    core::{HSTRING, PCWSTR},
};

/// More than any menu needs.
const MOST: usize = 32;
/// A larger template is not a blank document.
const LARGEST: u64 = 64 << 20;

#[derive(Clone, Debug, PartialEq)]
enum Content {
    Bytes(Vec<u8>),
    Copy(PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Template {
    /// Without the dot.
    pub extension: String,
    /// As Windows calls the kind of file.
    pub title: String,
    content: Content,
}

impl Template {
    /// A file with this content.
    pub fn with(extension: &str, content: impl Into<Vec<u8>>) -> Self {
        Self {
            extension: extension.into(),
            title: extension.into(),
            content: Content::Bytes(content.into()),
        }
    }

    /// Never writes into a file that is already there. Returns the name.
    pub fn create(&self, parent: &Path, stem: &str) -> io::Result<String> {
        let content = match &self.content {
            Content::Bytes(bytes) => bytes.clone(),
            Content::Copy(path) if path.metadata()?.len() > LARGEST => {
                return Err(io::ErrorKind::FileTooLarge.into());
            }
            Content::Copy(path) => std::fs::read(path)?,
        };
        for n in 1..10_000 {
            let name = match n {
                1 => format!("{stem}.{}", self.extension),
                n => format!("{stem} ({n}).{}", self.extension),
            };
            let path = parent.join(&name);
            let mut file = match File::create_new(&path) {
                Ok(file) => file,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            };
            if let Err(error) = file.write_all(&content) {
                drop(file);
                // A part of a document must not look like a whole one.
                let _ = std::fs::remove_file(&path);
                return Err(error);
            }
            return Ok(name);
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }
}

type Values = Vec<(
    String,
    windows::Win32::System::Registry::REG_VALUE_TYPE,
    Vec<u8>,
)>;

fn content(values: &Values, folders: &[PathBuf]) -> Option<Content> {
    let find = |name: &str| values.iter().find(|v| v.0.eq_ignore_ascii_case(name));
    if ["Handler", "Command"]
        .iter()
        .any(|name| find(name).is_some())
    {
        return None;
    }
    if let Some(file) = find("FileName") {
        let name = run::expanded(&startup::string(&file.2)).ok()?;
        // An absolute name takes the place of the folder.
        let mut paths = folders.iter().map(|folder| folder.join(&name));
        return paths
            .find(|path| path.is_absolute() && path.is_file())
            .map(Content::Copy);
    }
    if let Some(data) = find("Data") {
        return Some(Content::Bytes(data.2.clone()));
    }
    find("NullFile").map(|_| Content::Bytes(Vec::new()))
}

fn type_name(extension: &str) -> String {
    let mut info = SHFILEINFOW::default();
    unsafe {
        SHGetFileInfoW(
            &HSTRING::from(format!("a.{extension}")),
            FILE_ATTRIBUTE_NORMAL,
            Some(&mut info),
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES,
        );
    }
    let end = info.szTypeName.iter().position(|&c| c == 0).unwrap_or(0);
    let name = String::from_utf16_lossy(&info.szTypeName[..end]);
    let name: String = name.chars().filter(|c| !c.is_control()).take(80).collect();
    if name.trim().is_empty() {
        extension.to_uppercase()
    } else {
        name
    }
}

/// The class that an extension belongs to. To list all values of hundreds of
/// extensions would take most of the time of the whole list.
fn class_of(extension: &str) -> Option<String> {
    // The name of a class is the name of a key, which has at most 255 characters.
    let mut data = [0u8; 1024];
    let mut size = data.len() as u32;
    let code = unsafe {
        RegGetValueW(
            HKEY_CLASSES_ROOT,
            &HSTRING::from(extension),
            PCWSTR::null(),
            RRF_RT_ANY | RRF_NOEXPAND | RRF_SUBKEY_WOW6464KEY,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    startup::check(code).ok()?;
    let class = startup::string(&data[..size as usize]);
    (!class.is_empty()).then_some(class)
}

/// Reads the registry. Run on a worker.
pub fn list() -> Vec<Template> {
    let open = |path: &str| startup::open(HKEY_CLASSES_ROOT, path).ok().flatten();
    let values = |path: &str| startup::values(&open(path)?).ok();
    let Some(classes) = open("") else {
        return Vec::new();
    };
    let mut folders: Vec<_> = super::folder(&FOLDERID_Templates).into_iter().collect();
    if let Ok(windows) = run::expanded(r"%SystemRoot%\ShellNew") {
        folders.push(windows.into());
    }
    let Ok(_sta) = super::Apartment::enter() else {
        return Vec::new();
    };
    let mut all: Vec<Template> = startup::keys(&classes)
        .into_iter()
        .filter_map(|class| {
            let extension = class.strip_prefix('.')?;
            // Links and libraries need more than a file with the right name.
            let name = Path::new(&class).as_os_str();
            if extension.is_empty()
                || extension.contains(['.', '/', ':', '*', '?', '"', '<', '>', '|'])
                || name.encode_wide().count() > 32
            {
                return None;
            }
            let found = values(&format!(r"{class}\ShellNew")).or_else(|| {
                let kind = class_of(&class)?;
                values(&format!(r"{class}\{kind}\ShellNew"))
            })?;
            Some(Template {
                content: content(&found, &folders)?,
                title: type_name(extension),
                extension: extension.to_lowercase(),
            })
        })
        .take(MOST)
        .collect();
    all.sort_by_cached_key(|t| (t.title.to_lowercase(), t.extension.clone()));
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::{REG_BINARY, REG_SZ};

    #[test]
    fn the_class_is_what_the_list_of_all_values_tells() {
        for extension in [".txt", ".zip", ".exe", ".no such ending"] {
            let key = startup::open(HKEY_CLASSES_ROOT, extension).unwrap();
            let all = key.map_or_else(Vec::new, |key| startup::values(&key).unwrap());
            let listed = all.iter().find(|v| v.0.is_empty());
            let listed = listed.map(|v| startup::string(&v.2));
            assert_eq!(class_of(extension), listed, "{extension}");
        }
        assert!(class_of(".exe").is_some());
    }

    #[test]
    fn only_files_that_need_no_program_are_offered() {
        let text = |text: &str| -> Vec<u8> {
            let wide = text.encode_utf16().chain([0]);
            wide.flat_map(u16::to_le_bytes).collect()
        };
        let value = |name: &str, data: Vec<u8>| (name.to_owned(), REG_SZ, data);
        let folder = std::env::temp_dir().join(format!("nw-template-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("blank.doc"), "blank").unwrap();
        let folders = [folder.clone()];
        let read = |values: Values| content(&values, &folders);
        let empty = value("NullFile", text(""));
        assert_eq!(read(vec![empty.clone()]), Some(Content::Bytes(vec![])));
        assert_eq!(
            read(vec![empty.clone(), value("Handler", text("{0}"))]),
            None
        );
        assert_eq!(read(vec![value("command", text("a.exe")), empty]), None);
        assert_eq!(read(vec![value("ItemName", text("A"))]), None);
        let data = ("Data".to_owned(), REG_BINARY, vec![1, 0, 2]);
        assert_eq!(read(vec![data]), Some(Content::Bytes(vec![1, 0, 2])));
        assert_eq!(read(vec![value("FileName", text("gone.doc"))]), None);
        let found = read(vec![value("FileName", text("blank.doc"))]).unwrap();
        let template = Template {
            content: found,
            ..Template::with("doc", b"")
        };
        assert_eq!(template.create(&folder, "New").unwrap(), "New.doc");
        assert_eq!(template.create(&folder, "New").unwrap(), "New (2).doc");
        assert_eq!(std::fs::read(folder.join("New (2).doc")).unwrap(), b"blank");
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn this_computer_can_create_a_text_file() {
        let all = list();
        let text = all.iter().find(|t| t.extension == "txt").unwrap();
        assert!(!text.title.is_empty());
        assert!(all.iter().all(|t| t.extension != "lnk"));
    }
}
