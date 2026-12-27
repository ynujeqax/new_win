//! Clipboard access is synchronous, bounded, and only on an explicit user
//! action. The list for Win + V is the one part that hears every change.
pub mod list;

use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{E_ACCESSDENIED, E_INVALIDARG, GlobalFree, HANDLE, HGLOBAL, HWND},
        System::{
            Com::{
                DVASPECT_CONTENT, FORMATETC, IDataObject, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
            },
            DataExchange::*,
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
            Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT, ReleaseStgMedium},
            StationsAndDesktops::{GetProcessWindowStation, GetUserObjectInformationW, UOI_NAME},
        },
        UI::Shell::{
            BHID_DataObject, CFSTR_DROPDESCRIPTION, DROPDESCRIPTION, DROPIMAGE_INVALID,
            DROPIMAGE_NOIMAGE, DragQueryFileW, HDROP, ILFree, SHCreateShellItemArrayFromIDLists,
            SHParseDisplayName,
        },
    },
    core::{Error, HSTRING, PCWSTR, Result, w},
};

const MOVE: u32 = 2;
const COPY: u32 = 5;

pub fn copy(owner: HWND, text: &str) -> Result<()> {
    if owner.is_invalid() || text.contains('\0') || text.is_empty() {
        return Err(Error::from_hresult(E_INVALIDARG));
    }
    let bytes: Vec<u8> = text
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    // Prepare before opening so a busy clipboard or allocation error never clears its contents.
    put(
        owner,
        vec![(u32::from(CF_UNICODETEXT.0), Block::new(&bytes)?)],
    )
}

/// An uncompressed image: its header and the pixels right after it.
pub fn copy_image(owner: HWND, image: &[u8]) -> Result<()> {
    if owner.is_invalid() || image.is_empty() {
        return Err(Error::from_hresult(E_INVALIDARG));
    }
    put(owner, vec![(u32::from(CF_DIB.0), Block::new(image)?)])
}

/// Global memory, owned until the clipboard accepts it.
struct Block(HGLOBAL);

impl Block {
    fn new(bytes: &[u8]) -> Result<Self> {
        unsafe {
            let block = Self(GlobalAlloc(GMEM_MOVEABLE, bytes.len())?);
            let target = GlobalLock(block.0).cast::<u8>();
            if target.is_null() {
                return Err(Error::from_thread());
            }
            target.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
            // A return value of zero also means the final lock was released.
            let _ = GlobalUnlock(block.0);
            Ok(block)
        }
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        unsafe {
            let _ = GlobalFree(Some(self.0));
        }
    }
}

/// A test has nothing to do with what the person copies. It only gets the
/// clipboard of a window station of its own.
pub fn allowed() -> bool {
    if !cfg!(any(test, feature = "test-profile")) {
        return true;
    }
    let mut name = [0u16; 64];
    let size = size_of_val(&name) as u32;
    let to = Some(name.as_mut_ptr().cast());
    let known = unsafe {
        GetProcessWindowStation()
            .and_then(|s| GetUserObjectInformationW(HANDLE(s.0), UOI_NAME, to, size, None))
    };
    known.is_ok() && !words_of(&name).eq_ignore_ascii_case("WinSta0")
}

/// The clipboard, which nobody else can open until this is dropped.
struct Opened;

impl Opened {
    /// Many programs look at every new thing in the clipboard and hold it for a
    /// moment.
    fn new(owner: HWND) -> Result<Self> {
        if !allowed() {
            return Err(Error::from_hresult(E_ACCESSDENIED));
        }
        let mut tries = 0;
        loop {
            match unsafe { OpenClipboard(Some(owner)) } {
                Err(e) if e.code() == E_ACCESSDENIED && tries < 10 => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                done => return done.map(|()| Self),
            }
            tries += 1;
        }
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

fn put(owner: HWND, blocks: Vec<(u32, Block)>) -> Result<()> {
    let _opened = Opened::new(owner)?;
    unsafe {
        EmptyClipboard()?;
        for (format, block) in blocks {
            SetClipboardData(format, Some(HANDLE(block.0.0)))?;
            // Successful SetClipboardData transfers ownership to Windows.
            std::mem::forget(block);
        }
    }
    Ok(())
}

fn effect_format() -> u32 {
    unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) }
}

/// DROPFILES: the offset of the list, a point, a flag, and "wide names".
fn file_list(paths: &[&Path]) -> Result<Vec<u8>> {
    let mut list: Vec<u8> = [20u32, 0, 0, 0, 1]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    for path in paths {
        let units: Vec<u16> = path.as_os_str().encode_wide().collect();
        if !path.is_absolute() || units.contains(&0) {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        list.extend(units.into_iter().chain([0]).flat_map(u16::to_le_bytes));
    }
    list.extend([0, 0]);
    Ok(list)
}

/// The same formats Explorer uses, so files can be pasted in both directions.
pub fn copy_files(owner: HWND, paths: &[&Path], cut: bool) -> Result<()> {
    if owner.is_invalid() || paths.is_empty() {
        return Err(Error::from_hresult(E_INVALIDARG));
    }
    let effect = if cut { MOVE } else { COPY };
    put(
        owner,
        vec![
            (u32::from(CF_HDROP.0), Block::new(&file_list(paths)?)?),
            (effect_format(), Block::new(&effect.to_le_bytes())?),
        ],
    )
}

pub fn has_files() -> bool {
    unsafe { IsClipboardFormatAvailable(u32::from(CF_HDROP.0)) }.is_ok()
}

pub fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

pub fn clear(owner: HWND) {
    if let Ok(_opened) = Opened::new(owner) {
        let _ = unsafe { EmptyClipboard() };
    }
}

/// Valid only while the caller keeps the block alive.
pub unsafe fn dropped_files(drop: HDROP) -> Vec<PathBuf> {
    unsafe {
        (0..DragQueryFileW(drop, u32::MAX, None))
            .map(|n| {
                let mut name = vec![0; DragQueryFileW(drop, n, None) as usize + 1];
                let len = DragQueryFileW(drop, n, Some(&mut name)) as usize;
                PathBuf::from(OsString::from_wide(&name[..len]))
            })
            .collect()
    }
}

/// What a drag of these files carries to any program.
pub fn data_object(paths: &[&Path]) -> Result<IDataObject> {
    let mut ids = Vec::with_capacity(paths.len());
    let result = (|| unsafe {
        for path in paths {
            let mut id = std::ptr::null_mut();
            SHParseDisplayName(&HSTRING::from(*path), None, &mut id, 0, None)?;
            ids.push(id.cast_const());
        }
        SHCreateShellItemArrayFromIDLists(&ids)?.BindToHandler(None, &BHID_DataObject)
    })();
    for id in ids {
        unsafe { ILFree(Some(id)) };
    }
    result
}

/// The files of a drag from any program. Empty when it carries none.
pub unsafe fn dragged_files(data: &IDataObject) -> Vec<PathBuf> {
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    };
    unsafe {
        let Ok(mut medium) = data.GetData(&format) else {
            return Vec::new();
        };
        let paths = dropped_files(HDROP(medium.u.hGlobal.0));
        ReleaseStgMedium(&mut medium);
        paths
    }
}

/// Whether Windows leaves out its own words beside the pointer during a drag.
pub fn hush_drop(data: &IDataObject, quiet: bool) -> Result<()> {
    let kind = if quiet {
        DROPIMAGE_NOIMAGE
    } else {
        DROPIMAGE_INVALID
    };
    // DROPDESCRIPTION: the kind and two texts of 260 units, here empty.
    let mut bytes = kind.0.to_le_bytes().to_vec();
    bytes.resize(size_of::<DROPDESCRIPTION>(), 0);
    let block = Block::new(&bytes)?;
    let format = FORMATETC {
        cfFormat: unsafe { RegisterClipboardFormatW(CFSTR_DROPDESCRIPTION) } as u16,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    };
    let medium = STGMEDIUM {
        tymed: TYMED_HGLOBAL.0 as u32,
        u: STGMEDIUM_0 { hGlobal: block.0 },
        ..Default::default()
    };
    unsafe { data.SetData(&format, &medium, true)? };
    // The data has taken it.
    std::mem::forget(block);
    Ok(())
}

/// The files and whether they were cut.
pub fn read_files(owner: HWND) -> Result<(Vec<PathBuf>, bool)> {
    let _opened = Opened::new(owner)?;
    unsafe {
        let files =
            GetClipboardData(u32::from(CF_HDROP.0)).map(|handle| dropped_files(HDROP(handle.0)));
        let cut = GetClipboardData(effect_format()).is_ok_and(|handle| {
            let block = HGLOBAL(handle.0);
            if GlobalSize(block) < size_of::<u32>() {
                return false;
            }
            let source = GlobalLock(block).cast::<u32>();
            if source.is_null() {
                return false;
            }
            let effect = source.read_unaligned();
            let _ = GlobalUnlock(block);
            effect & MOVE != 0
        });
        Ok((files?, cut))
    }
}

/// What a paste can make a file of when nobody has copied files.
pub enum Loose {
    Text(String),
    /// A whole PNG file, with everything that is clear in the picture.
    Png(Vec<u8>),
    /// A BMP file without its first 14 bytes.
    Dib(Vec<u8>),
}

fn png_format() -> u32 {
    unsafe { RegisterClipboardFormatW(w!("PNG")) }
}

pub fn has_loose() -> bool {
    let formats = [CF_UNICODETEXT.0.into(), png_format(), CF_DIB.0.into()];
    let there = |&format: &u32| unsafe { IsClipboardFormatAvailable(format) }.is_ok();
    formats.iter().any(there)
}

/// A program that offers both, such as a table, means the words.
pub fn read_loose(owner: HWND) -> Result<Loose> {
    let _opened = Opened::new(owner)?;
    unsafe {
        let text = bytes(CF_UNICODETEXT.0.into()).map(|text| Loose::Text(words(&text)));
        text.or_else(|_| bytes(png_format()).map(Loose::Png))
            .or_else(|_| bytes(CF_DIB.0.into()).map(Loose::Dib))
    }
}

/// Up to the first U+0000, or all of it.
fn words(text: &[u8]) -> String {
    let units = text.as_chunks().0.iter();
    words_of(&units.map(|&u| u16::from_le_bytes(u)).collect::<Vec<_>>())
}

fn words_of(units: &[u16]) -> String {
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

/// A copy of what the open clipboard has in this format.
unsafe fn bytes(format: u32) -> Result<Vec<u8>> {
    unsafe {
        let block = HGLOBAL(GetClipboardData(format)?.0);
        let source = GlobalLock(block).cast::<u8>();
        if source.is_null() {
            return Err(Error::from_thread());
        }
        let copy = std::slice::from_raw_parts(source, GlobalSize(block)).to_vec();
        let _ = GlobalUnlock(block);
        Ok(copy)
    }
}

/// U+0000 must be present within the bounded preview, even on a malformed clipboard.
fn decode_prefix(units: &[u16]) -> Result<String> {
    let end = units
        .iter()
        .position(|&c| c == 0)
        .ok_or_else(|| Error::from_hresult(E_INVALIDARG))?;
    String::from_utf16(&units[..end]).map_err(|_| Error::from_hresult(E_INVALIDARG))
}

pub fn read_for_paste(owner: HWND) -> Result<String> {
    let _opened = Opened::new(owner)?;
    unsafe {
        GetClipboardData(u32::from(CF_UNICODETEXT.0)).and_then(|handle| {
            let block = HGLOBAL(handle.0);
            let count = (GlobalSize(block) / 2).min(1025);
            let src = GlobalLock(block).cast::<u16>();
            if src.is_null() {
                return Err(Error::from_thread());
            }
            // The pointer is borrowed exclusively inside the clipboard lock.
            let decoded = decode_prefix(std::slice::from_raw_parts(src, count));
            let _ = GlobalUnlock(block);
            decoded
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_text_is_rejected_without_accessing_a_clipboard() {
        assert!(decode_prefix(&[]).is_err());
        assert!(decode_prefix(&[65]).is_err());
        assert!(decode_prefix(&[0xd800, 0]).is_err());
        assert_eq!(decode_prefix(&[0x0410, 0, 0x0411]).unwrap(), "А");
    }

    #[test]
    fn words_end_at_the_first_zero() {
        let text: Vec<u8> = "Київ\r\n\0rest"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(words(&text), "Київ\r\n");
        assert_eq!(words(&text[..7]), "Киї");
        assert_eq!(words(&[]), "");
    }

    #[test]
    fn windows_reads_back_the_same_file_list() {
        let paths = [Path::new(r"C:\Тека\a b.txt"), Path::new(r"D:\x")];
        let block = Block::new(&file_list(&paths).unwrap()).unwrap();
        assert_eq!(unsafe { dropped_files(HDROP(block.0.0)) }, paths);
        assert!(file_list(&[Path::new("relative")]).is_err());
    }
}
