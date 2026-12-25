//! Exact, explicitly typed paths. No enumeration, shell parsing, or history.
use crate::native::local;
use std::{
    io,
    path::{Path, PathBuf},
};
use windows::Win32::Storage::FileSystem::FILE_ID_INFO;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Issue {
    Invalid,
    Unsupported,
    Missing,
    Denied,
    Excluded,
    Changed,
    Unavailable,
}

impl From<io::Error> for Issue {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::InvalidInput => Self::Invalid,
            io::ErrorKind::Unsupported => Self::Unsupported,
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => Self::Missing,
            io::ErrorKind::PermissionDenied
                if error
                    .get_ref()
                    .is_some_and(|cause| cause.is::<local::Excluded>()) =>
            {
                Self::Excluded
            }
            io::ErrorKind::PermissionDenied => Self::Denied,
            io::ErrorKind::InvalidData => Self::Changed,
            _ => Self::Unavailable,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    path: PathBuf,
    directory_only: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    path: PathBuf,
    id: FILE_ID_INFO,
    directory: bool,
}

fn component(name: &str) -> bool {
    if name.is_empty()
        || name.ends_with(['.', ' '])
        || name.contains([':', '"', '*', '?', '<', '>', '|'])
    {
        return false;
    }
    // Device names are reserved even when followed by an extension.
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "AUX" | "NUL" | "PRN" | "CONIN$" | "CONOUT$"
    ) {
        return false;
    }
    !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| n.chars().count() == 1 && "123456789¹²³".contains(n))
}

impl Query {
    pub const MAX_UNITS: usize = 512;

    /// None leaves ordinary app, setting and arithmetic searches alone.
    /// An invalid path is a path error, never a command or a fuzzy match.
    pub fn parse(input: &str) -> Result<Option<Self>, Issue> {
        Self::parse_bounded(input, Self::MAX_UNITS)
    }

    fn parse_bounded(input: &str, limit: usize) -> Result<Option<Self>, Issue> {
        let raw = input.trim_start();
        let text = raw.strip_prefix('"').unwrap_or(raw);
        if text.starts_with(r"\\") || text.starts_with("//") {
            return Err(Issue::Unsupported);
        }
        if !matches!(text.as_bytes(), [drive, b':', ..] if drive.is_ascii_alphabetic()) {
            return Ok(None);
        }
        let text = if raw.starts_with('"') {
            text.trim_end().strip_suffix('"').ok_or(Issue::Invalid)?
        } else {
            text
        };
        if !matches!(text.as_bytes().get(2), Some(b'\\' | b'/'))
            || input.encode_utf16().count() > limit
            || input.chars().any(|c| {
                c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
        {
            return Err(Issue::Invalid);
        }
        let path = text.replace('/', r"\");
        let directory_only = path.ends_with('\\');
        let tail = &path[3..];
        if !tail.is_empty()
            && !tail
                .strip_suffix('\\')
                .unwrap_or(tail)
                .split('\\')
                .all(component)
        {
            return Err(Issue::Invalid);
        }
        let path = if path.len() > 3 {
            path.trim_end_matches('\\')
        } else {
            &path
        };
        Ok(Some(Self {
            path: path.into(),
            directory_only,
        }))
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub fn resolve(self) -> Result<Item, Issue> {
        self.resolve_excluding(&[])
    }

    pub(super) fn resolve_excluding(mut self, excluded: &[FILE_ID_INFO]) -> Result<Item, Issue> {
        let (file, id, directory) = local::identify_excluding(&self.path, excluded)?;
        if self.directory_only && !directory {
            return Err(Issue::Invalid);
        }
        if let Some(typed) = self.path.file_name() {
            let actual = local::leaf_name(&file)?;
            if actual != typed {
                self.path.set_file_name(actual);
                // An expanded short name must still be an allowed path.
                Self::parse(self.path.to_str().ok_or(Issue::Unsupported)?)?
                    .ok_or(Issue::Invalid)?;
            }
        }
        Ok(Item {
            path: self.path,
            id,
            directory,
        })
    }
}

impl Item {
    pub const STAMP_LEN: usize = 49;
    pub const WINDOW_PATH_UNITS: usize = 32767;

    /// An expectation captured during enumeration. The consumer still
    /// verifies the actual handle, including the exact spelling of the leaf.
    pub(crate) fn from_listing(path: PathBuf, id: FILE_ID_INFO, directory: bool) -> Self {
        Self {
            path,
            id,
            directory,
        }
    }

    pub(crate) fn enumerated(
        child: &std::fs::DirEntry,
        include_hidden: bool,
    ) -> Result<Self, Issue> {
        let path = child.path();
        Self::plain(&path)?;
        let (id, directory) =
            local::child_identity(child, include_hidden)?.ok_or(Issue::Excluded)?;
        Ok(Self {
            path,
            id,
            directory,
        })
    }

    /// A child whose identity came with the listing of its folder.
    pub(crate) fn listed(path: PathBuf, id: FILE_ID_INFO, directory: bool) -> Result<Self, Issue> {
        Self::plain(&path)?;
        Ok(Self::from_listing(path, id, directory))
    }

    /// The path means the same when somebody types it.
    fn plain(path: &Path) -> Result<(), Issue> {
        let query = Query::parse(path.to_str().ok_or(Issue::Invalid)?)?.ok_or(Issue::Invalid)?;
        if query.path.as_os_str() != path.as_os_str() {
            return Err(Issue::Invalid);
        }
        Ok(())
    }

    /// A fixed-width expectation, never authority to open a file. The receiver
    /// must independently verify the requested local path before using it.
    pub fn stamp(&self) -> String {
        let kind = if self.directory { 'd' } else { 'f' };
        format!(
            "{kind}{:016x}{:032x}",
            self.id.VolumeSerialNumber,
            u128::from_be_bytes(self.id.FileId.Identifier)
        )
    }

    pub fn from_request(path: &Path, stamp: &str) -> Option<Self> {
        Self::from_stamp(path, stamp, Query::MAX_UNITS)
    }

    /// A checked Explorer path can be longer than a Start search or a
    /// persisted bookmark. Keep all other component and stamp checks.
    pub fn from_window_request(path: &Path, stamp: &str) -> Option<Self> {
        Self::from_stamp(path, stamp, Self::WINDOW_PATH_UNITS)
    }

    fn from_stamp(path: &Path, stamp: &str, limit: usize) -> Option<Self> {
        if stamp.len() != Self::STAMP_LEN
            || !stamp.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
        {
            return None;
        }
        let directory = match stamp.as_bytes()[0] {
            b'f' => false,
            b'd' => true,
            _ => return None,
        };
        let query = Query::parse_bounded(path.to_str()?, limit).ok()??;
        if query.path.as_os_str() != path.as_os_str() || (!directory && query.directory_only) {
            return None;
        }
        let mut id = FILE_ID_INFO {
            VolumeSerialNumber: u64::from_str_radix(&stamp[1..17], 16).ok()?,
            ..Default::default()
        };
        id.FileId.Identifier = u128::from_str_radix(&stamp[17..], 16).ok()?.to_be_bytes();
        Some(Self {
            path: query.path,
            id,
            directory,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn id(&self) -> FILE_ID_INFO {
        self.id
    }

    pub fn is_directory(&self) -> bool {
        self.directory
    }

    pub fn verify(&self) -> Result<(), Issue> {
        self.checked_handle().map(drop)
    }

    /// Read attributes from the same handle that proved this item's identity.
    pub fn metadata(&self) -> Result<std::fs::Metadata, Issue> {
        Ok(self.checked_handle()?.metadata()?)
    }

    fn checked_handle(&self) -> Result<std::fs::File, Issue> {
        let (file, id, directory) = local::identify(&self.path)?;
        if self.id != id || self.directory != directory {
            return Err(Issue::Changed);
        }
        if let Some(name) = self.path.file_name()
            && local::leaf_name(&file)? != name
        {
            return Err(Issue::Changed);
        }
        Ok(file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn explicit_path_grammar_precedes_any_io() {
        for text in ["", "4 / 2", "settings", "orbit.png", "https://example.org"] {
            assert_eq!(Query::parse(text), Ok(None));
        }
        for text in [
            r"\\server\file",
            r"\\?\C:\item",
            r"\\.\NUL",
            "//server/file",
        ] {
            assert_eq!(Query::parse(text), Err(Issue::Unsupported));
        }
        for text in [
            r"C:relative",
            r"C:\..\doc",
            r"C:\folder\.\item",
            r"C:\a\\b",
            r"C:\file:stream",
            r#"C:\doc" /switch"#,
            r"C:\aux.txt",
            r"C:\COM¹.log",
            r"C:\lpt9",
            r"C:\NUL .xml",
            r"C:\item.",
            r"C:\item ",
            "C:\\a\0x",
            r"C:\*.txt",
            r#""C:\unfinished"#,
            "C:\\\u{202e}txt",
        ] {
            assert_eq!(Query::parse(text), Err(Issue::Invalid), "{text:?}");
        }
        let parsed = Query::parse(r#" "C:/Фото/a & b.🙂.txt" "#)
            .unwrap()
            .unwrap();
        assert_eq!(parsed.path, Path::new(r"C:\Фото\a & b.🙂.txt"));
        assert!(!parsed.directory_only);
        assert!(Query::parse(r"C:\").unwrap().unwrap().directory_only);
        assert_eq!(
            Query::parse(&format!("C:\\{}", "🙂".repeat(255))),
            Err(Issue::Invalid)
        );
    }

    #[test]
    fn uses_the_actual_leaf_name_for_exact_selection() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("new-win-spelling-{}", std::process::id()));
        fs::create_dir(&root)?;
        let path = root.join("Мої Дані.Txt");
        fs::write(&path, b"one")?;
        let typed = root.join("мої дані.txt");
        let result = Query::parse(typed.to_str().unwrap())
            .unwrap()
            .unwrap()
            .resolve();
        // A case-sensitive directory may legitimately refuse the second spelling.
        let exists = typed.try_exists()?;
        fs::remove_file(&path)?;
        fs::remove_dir(root)?;
        if exists {
            assert_eq!(result.unwrap().path(), path);
        } else {
            assert_eq!(result, Err(Issue::Missing));
        }
        Ok(())
    }

    #[test]
    fn replacement_at_the_same_path_is_not_the_original_result() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("new-win-path-{}", std::process::id()));
        fs::create_dir(&root)?;
        let path = root.join("приклад 1.txt");
        let old = root.join("previous");
        fs::write(&path, b"one")?;
        let resolve = |p: &Path| {
            Query::parse(p.to_str().unwrap())
                .unwrap()
                .unwrap()
                .resolve()
                .unwrap()
        };
        let dir = resolve(&root);
        let file = resolve(&path);
        assert!(dir.is_directory() && !file.is_directory());
        assert_eq!(file.verify(), Ok(()));
        fs::rename(&path, &old)?;
        assert_eq!(file.verify(), Err(Issue::Missing));
        fs::write(&path, b"two")?;
        assert_eq!(file.verify(), Err(Issue::Changed));
        assert_eq!(resolve(&path).verify(), Ok(()));
        fs::remove_file(&path)?;
        fs::create_dir(&path)?;
        assert_eq!(file.verify(), Err(Issue::Changed));
        fs::remove_dir(&path)?;
        fs::remove_file(old)?;
        assert_eq!(dir.verify(), Ok(()));
        fs::remove_dir(root)?;
        Ok(())
    }
}
