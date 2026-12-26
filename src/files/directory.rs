//! Enumerate names and IDs in the same pass. Opening every child would
//! race replacement and add a filesystem round trip for each entry.
use super::*;
use crate::{native::local, start::paths::Item};
use std::{
    fs::File,
    mem::{offset_of, size_of_val},
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle},
};
use windows::Win32::{Foundation::*, Storage::FileSystem::*};

impl FolderOrigin {
    pub fn identifies(self, folder: &Item) -> bool {
        folder.is_directory() && self == Self::local(folder.id())
    }

    /// A resolved current folder may correct the case of the last component.
    /// Keep the original parent and reject short-name aliases even for the same ID.
    pub fn identifies_at(self, path: &Path, folder: &Item) -> bool {
        use std::os::windows::ffi::OsStrExt;

        if !self.identifies(folder) {
            return false;
        }
        let actual = folder.path();
        if path == actual {
            return true;
        }
        if path.parent() != actual.parent() {
            return false;
        }
        let (Some(typed), Some(resolved)) = (path.file_name(), actual.file_name()) else {
            return false;
        };
        local::equal_name(
            &typed.encode_wide().collect::<Vec<_>>(),
            &resolved.encode_wide().collect::<Vec<_>>(),
        )
    }

    /// Ctrl+N starts from an address that may have been typed with different
    /// casing. Normalize only the leaf after verifying the directory ID.
    pub fn checked_folder(self, mut path: PathBuf) -> io::Result<Item> {
        let (file, id, directory) = local::identify(&path)?;
        if !directory || self != Self::local(id) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        if path.file_name().is_some() {
            path.set_file_name(local::leaf_name(&file)?);
        }
        Ok(Item::from_listing(path, id, true))
    }

    pub(crate) fn identity(self) -> Option<FILE_ID_INFO> {
        let Self::Local(bytes) = self else {
            return None;
        };
        let mut id = FILE_ID_INFO {
            VolumeSerialNumber: u64::from_le_bytes(bytes[..8].try_into().ok()?),
            ..Default::default()
        };
        id.FileId.Identifier.copy_from_slice(&bytes[8..]);
        Some(id)
    }
}

impl Listing {
    /// Check the data we actually received, even if a temporary substitution
    /// has already been undone by the time the path is checked again.
    pub fn confirms(&self, path: &Path, item: &Item) -> bool {
        if item.path() == path {
            return self.origin.identifies(item);
        }
        item.path().parent() == Some(path)
            && self.entries.iter().any(|entry| {
                Some(entry.name.as_os_str()) == item.path().file_name()
                    && entry.folder == item.is_directory()
                    && !entry.link
                    && entry.identity(self.origin) == Some(item.id())
            })
    }
}

impl Entry {
    pub(crate) fn identity(&self, origin: FolderOrigin) -> Option<FILE_ID_INFO> {
        let mut id = self.parent(origin).identity()?;
        id.FileId.Identifier = self.file_id?;
        Some(id)
    }

    /// Where the item is, given the folder on screen.
    pub fn path(&self, folder: &Path) -> PathBuf {
        let common = self.common.as_deref();
        common.map_or(folder, |c| &c.path).join(&self.name)
    }

    /// The folder it was read from, given the one on screen.
    pub(crate) fn parent(&self, origin: FolderOrigin) -> FolderOrigin {
        self.common.as_deref().map_or(origin, |c| c.origin)
    }

    /// It is in a folder that all users of the computer share.
    pub fn is_common(&self) -> bool {
        self.common.is_some()
    }

    pub(super) fn windows(
        name: OsString,
        flags: u32,
        length: u64,
        modified: Option<SystemTime>,
        created: Option<SystemTime>,
        file_id: Option<[u8; 16]>,
    ) -> Self {
        let folder = flags & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
        let link = flags & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0;
        let hidden = flags & FILE_ATTRIBUTE_HIDDEN.0 != 0;
        let told = FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM;
        // A shortcut is listed without its ending, and stands where the name
        // on the screen belongs.
        let path = Path::new(&name);
        let shown = match path.extension() {
            Some(end) if !folder && end.eq_ignore_ascii_case("lnk") => path.file_stem(),
            _ => None,
        };
        let order = local::name_order(shown.unwrap_or(&name));
        let key = name.to_string_lossy().to_lowercase();
        Self {
            folder,
            hidden,
            system: hidden && flags & FILE_ATTRIBUTE_SYSTEM.0 != 0,
            attributes: flags & told.0,
            link,
            split: order.len() as u32,
            keys: [&order[..], key.as_bytes()].concat().into(),
            name,
            size: (!folder && !link).then_some(length),
            modified,
            created,
            file_id,
            common: None,
            twin: false,
        }
    }
}

/// A driver may support FileIdInfo but not batched IDs. In that case
/// collect metadata and identity together for regular local entries only.
/// A denied lookup leaves the row visible without granting it a new ID.
pub(super) fn fallback(child: fs::DirEntry, origin: FolderOrigin) -> io::Result<Entry> {
    use std::os::windows::fs::MetadataExt;
    if let Some(parent) = origin.identity()
        && let Ok((handle, id, _)) = local::identify(&child.path())
        && id.VolumeSerialNumber == parent.VolumeSerialNumber
        && let Ok(meta) = handle.metadata()
    {
        return Ok(Entry::windows(
            child.file_name(),
            meta.file_attributes(),
            meta.len(),
            meta.modified().ok(),
            meta.created().ok(),
            (id.FileId.Identifier != [0; 16]).then_some(id.FileId.Identifier),
        ));
    }
    Entry::read(child)
}

// The Win32 API supplies variable-length records, each aligned to eight
// bytes. The buffer is initialized u64 storage, never uninitialized memory.
fn records(
    mut data: &[u64],
    visit: &mut impl FnMut(&FILE_ID_EXTD_DIR_INFO, &[u16]) -> io::Result<()>,
) -> io::Result<()> {
    const NAME: usize = offset_of!(FILE_ID_EXTD_DIR_INFO, FileName);
    loop {
        let len = size_of_val(data);
        if len < size_of::<FILE_ID_EXTD_DIR_INFO>() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // The fixed header has only integer fields. The variable name is
        // read separately after checking both its length and record extent.
        let row = unsafe { data.as_ptr().cast::<FILE_ID_EXTD_DIR_INFO>().read() };
        let next = row.NextEntryOffset as usize;
        let end = if next == 0 { len } else { next };
        let bytes = row.FileNameLength as usize;
        if end > len
            || !end.is_multiple_of(8)
            || !bytes.is_multiple_of(2)
            || bytes == 0
            || NAME.checked_add(bytes).is_none_or(|n| n > end)
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let name = unsafe {
            std::slice::from_raw_parts(
                data.as_ptr().cast::<u8>().add(NAME).cast::<u16>(),
                bytes / 2,
            )
        };
        const DOT: u16 = b'.' as u16;
        if name != [DOT] && name != [DOT, DOT] {
            if name
                .iter()
                .any(|&c| [0, b'/' as u16, b':' as u16, b'\\' as u16].contains(&c))
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
            visit(&row, name)?;
        }
        if next == 0 {
            return Ok(());
        }
        data = &data[next / 8..];
    }
}

fn append(data: &[u64], out: &mut Vec<Entry>, cancelled: &impl Fn() -> bool) -> io::Result<()> {
    records(data, &mut |row, name| {
        if cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        out.push(entry(row, name)?);
        Ok(())
    })
}

pub(super) fn entry(row: &FILE_ID_EXTD_DIR_INFO, name: &[u16]) -> io::Result<Entry> {
    let id = row.FileId.Identifier;
    Ok(Entry::windows(
        OsString::from_wide(name),
        row.FileAttributes,
        u64::try_from(row.EndOfFile).map_err(|_| io::ErrorKind::InvalidData)?,
        local::system_time(row.LastWriteTime),
        local::system_time(row.CreationTime),
        (id != [0; 16]).then_some(id),
    ))
}

/// Opens exactly this folder, not another one that took its place.
pub(crate) fn open_item(folder: &Item) -> io::Result<File> {
    let (handle, id, _) = local::identity_from_handle(open(folder.path())?, true)?;
    if id != folder.id() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(handle)
}

/// A folder itself, never the target of a link in its place.
pub(crate) fn open(path: &Path) -> io::Result<File> {
    File::options()
        .access_mode((FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES).0)
        .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE).0)
        .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(path)
}

pub(super) fn read(
    path: &Path,
    origin: FolderOrigin,
    cancelled: &impl Fn() -> bool,
) -> io::Result<Option<Vec<Entry>>> {
    if !matches!(origin, FolderOrigin::Local(_)) {
        return Ok(None);
    }
    let (handle, id, _) = local::identity_from_handle(open(path)?, true)?;
    if origin != FolderOrigin::local(id) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut rows = Vec::new();
    let known = batches(&handle, |data| {
        if cancelled() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        append(data, &mut rows, cancelled)
    })?;
    // The room for more files would stay as long as the window.
    rows.shrink_to_fit();
    Ok(known.then_some(rows))
}

/// Every record of an open folder. False when its driver has no such records.
pub(crate) fn each(
    folder: &File,
    mut visit: impl FnMut(&FILE_ID_EXTD_DIR_INFO, &[u16]) -> io::Result<()>,
) -> io::Result<bool> {
    batches(folder, |data| records(data, &mut visit))
}

fn batches(handle: &File, mut take: impl FnMut(&[u64]) -> io::Result<()>) -> io::Result<bool> {
    let mut buffer = vec![0u64; 8192];
    let mut class = FileIdExtdDirectoryRestartInfo;
    loop {
        // GetFileInformationByHandleEx is synchronous. It can write at most
        // the supplied byte count. This enumeration owns its handle.
        let status = unsafe {
            GetFileInformationByHandleEx(
                HANDLE(handle.as_raw_handle()),
                class,
                buffer.as_mut_ptr().cast(),
                size_of_val(buffer.as_slice()) as u32,
            )
        };
        match status {
            Ok(()) => take(&buffer)?,
            Err(e) if e.code() == ERROR_NO_MORE_FILES.to_hresult() => return Ok(true),
            Err(e)
                if class == FileIdExtdDirectoryRestartInfo
                    && [
                        ERROR_INVALID_PARAMETER,
                        ERROR_INVALID_FUNCTION,
                        ERROR_NOT_SUPPORTED,
                        ERROR_CALL_NOT_IMPLEMENTED,
                    ]
                    .iter()
                    .any(|code| e.code() == code.to_hresult()) =>
            {
                return Ok(false);
            }
            Err(e) => return Err(e.into()),
        }
        class = FileIdExtdDirectoryInfo;
    }
}

#[cfg(test)]
mod tests;
