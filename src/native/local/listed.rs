//! A row captured without filesystem I/O. Never replace a known identity
//! with a fresh lookup by name when a worker eventually receives the job.
use super::*;
use crate::{
    files::{FolderOrigin, Listing},
    start::paths::Item,
};
#[cfg(test)]
mod tests;

#[derive(Clone, Debug)]
pub struct Listed {
    path: PathBuf,
    parent: FolderOrigin,
    id: Option<FILE_ID_INFO>,
    directory: bool,
    link: bool,
    bytes: Option<u64>,
    modified: Option<SystemTime>,
}

impl Listed {
    pub fn new(folder: &Path, listing: &Listing, source: usize) -> Option<Self> {
        let e = listing.entries.get(source)?;
        if !folder.is_absolute()
            || listing.origin == FolderOrigin::Unread
            || Path::new(&e.name).file_name() != Some(e.name.as_os_str())
            || e.name.encode_wide().any(|ch| ch == 0 || ch == b':' as u16)
        {
            return None;
        }
        Some(Self {
            path: e.path(folder),
            parent: e.parent(listing.origin),
            id: e.identity(listing.origin),
            directory: e.folder,
            link: e.link,
            bytes: e.size,
            modified: e.modified,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_directory(&self) -> bool {
        self.directory
    }

    /// Keep the existing checked routes for regular local entries. They
    /// independently verify the item in the receiving process.
    pub fn item(&self) -> Option<Item> {
        if self.link {
            return None;
        }
        Some(Item::from_listing(
            self.path.clone(),
            self.id?,
            self.directory,
        ))
    }

    fn check_parent(&self) -> io::Result<()> {
        let parent = self.path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        if matches!(self.parent, FolderOrigin::Local(_)) {
            if self.id.is_none() && !self.link {
                return Err(io::ErrorKind::Unsupported.into());
            }
            if FolderOrigin::read(parent) != self.parent {
                return Err(io::ErrorKind::InvalidData.into());
            }
        }
        Ok(())
    }

    fn check_metadata(&self, meta: &fs::Metadata) -> io::Result<()> {
        let flags = meta.file_attributes();
        if (flags & FILE_ATTRIBUTE_DIRECTORY.0 != 0) != self.directory
            || (flags & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0) != self.link
            // A file ID already proves this is the same file. Its contents may
            // have changed since the folder was read.
            || (self.id.is_none() && self.bytes.is_some_and(|n| n != meta.len()))
            || (self.id.is_none()
                && !self.directory
                && self
                    .modified
                    .is_some_and(|t| meta.modified().ok() != Some(t)))
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(())
    }

    // Explicit operations can include links and paths without a local ID.
    // Check the link itself without traversing the target.
    fn attributes(&self) -> io::Result<File> {
        self.check_parent()?;
        let handle = File::options()
            .access_mode(FILE_READ_ATTRIBUTES.0)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
            .custom_flags((FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS).0)
            .open(&self.path)?;
        self.check_metadata(&handle.metadata()?)?;
        if let Some(id) = self.id
            && (handle_id(&handle)? != id
                || self.path.file_name() != Some(leaf_name(&handle)?.as_os_str()))
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(handle)
    }

    pub fn verify(&self) -> io::Result<()> {
        self.attributes().map(drop)
    }

    /// Hold a verified local file until Windows has accepted the request.
    /// Never open a reparse target just to inspect the selected row.
    pub(in crate::native) fn handoff<T>(&self, send: impl FnOnce(&Path) -> T) -> io::Result<T> {
        if self.directory {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let _guard = if let Some(id) = self.id
            && !self.link
        {
            self.check_parent()?;
            let file = hold_file(&self.path, id)?;
            self.check_metadata(&file.metadata()?)?;
            file
        } else {
            self.attributes()?
        };
        self.check_parent()?;
        Ok(send(&self.path))
    }

    /// Previews may only read regular files from a known local parent.
    /// Read exactly this handle, then discard stale results after decoding.
    pub(super) fn read<T>(&self, consume: impl FnOnce(&File) -> io::Result<T>) -> io::Result<T> {
        if self.directory || self.link || !matches!(self.parent, FolderOrigin::Local(_)) {
            return Err(io::ErrorKind::Unsupported.into());
        }
        self.check_parent()?;
        validate_file(&self.path)?;
        let id = self.id.ok_or(io::ErrorKind::Unsupported)?;
        let file = read_expected(
            &self.path,
            id,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        )?;
        self.check_metadata(&file.metadata()?)?;
        let output = consume(&file)?;
        self.verify()?;
        Ok(output)
    }

    pub fn preview(&self) -> io::Result<crate::files::Text> {
        self.read(|file| super::words(&self.path, file, crate::files::PREVIEW))
    }

    pub fn size(&self, cancel: impl Fn() -> bool) -> io::Result<Size> {
        if !self.directory || self.link || !matches!(self.parent, FolderOrigin::Local(_)) {
            return Err(io::ErrorKind::Unsupported.into());
        }
        let _slot = size_slot(r"Local\new_win.Files.measure", &cancel)?;
        validate(&self.path, true)?;
        let _handle = self.attributes()?;
        let start = Instant::now();
        let result = measure(&self.path, cancel, || start.elapsed() >= super::SIZE_TIME)?;
        self.verify()?;
        Ok(result)
    }
}
