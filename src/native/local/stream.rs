//! A verified file as a stream for the readers of Windows. They receive this
//! open handle and never a name they could open again. The handle shares
//! deletion, so a file on show can still be renamed or removed.
use std::{ffi::c_void, fs::File, io, os::windows::fs::FileExt, sync::Mutex};
use windows::{
    Storage::Streams::IRandomAccessStream,
    Win32::{
        Foundation::*,
        System::{
            Com::*,
            WinRT::{BSOS_DEFAULT, CreateRandomAccessStreamOverStream},
        },
    },
    core::{Error, HRESULT, Ref, Result, implement},
};

#[implement(IStream)]
struct Reader {
    file: File,
    at: Mutex<u64>,
}

/// For the older readers.
pub(super) fn plain(file: &File) -> io::Result<IStream> {
    let file = file.try_clone()?;
    let at = Mutex::new(0);
    Ok(Reader { file, at }.into())
}

pub(super) fn open(file: &File) -> io::Result<IRandomAccessStream> {
    let stream = plain(file)?;
    Ok(unsafe { CreateRandomAccessStreamOverStream(&stream, BSOS_DEFAULT) }?)
}

fn denied<T>() -> Result<T> {
    Err(Error::from_hresult(STG_E_ACCESSDENIED))
}

impl ISequentialStream_Impl for Reader_Impl {
    fn Read(&self, out: *mut c_void, size: u32, read: *mut u32) -> HRESULT {
        if out.is_null() {
            return STG_E_INVALIDPOINTER;
        }
        let Ok(mut at) = self.at.lock() else {
            return E_FAIL;
        };
        // The caller owns `size` writable bytes at `out`.
        let buffer = unsafe { std::slice::from_raw_parts_mut(out.cast::<u8>(), size as usize) };
        let mut done = 0;
        while done < buffer.len() {
            match self.file.seek_read(&mut buffer[done..], *at + done as u64) {
                Ok(0) => break,
                Ok(n) => done += n,
                Err(error) => return Error::from(error).code(),
            }
        }
        *at += done as u64;
        if !read.is_null() {
            unsafe { *read = done as u32 };
        }
        if done < buffer.len() { S_FALSE } else { S_OK }
    }

    fn Write(&self, _: *const c_void, _: u32, _: *mut u32) -> HRESULT {
        STG_E_ACCESSDENIED
    }
}

impl IStream_Impl for Reader_Impl {
    fn Seek(&self, offset: i64, origin: STREAM_SEEK, position: *mut u64) -> Result<()> {
        let mut at = self.at.lock().map_err(|_| Error::from_hresult(E_FAIL))?;
        let base = match origin {
            STREAM_SEEK_SET => 0,
            STREAM_SEEK_CUR => *at,
            STREAM_SEEK_END => self.file.metadata()?.len(),
            _ => return Err(Error::from_hresult(STG_E_INVALIDFUNCTION)),
        };
        *at = base
            .checked_add_signed(offset)
            .ok_or_else(|| Error::from_hresult(STG_E_INVALIDFUNCTION))?;
        if !position.is_null() {
            unsafe { *position = *at };
        }
        Ok(())
    }

    fn SetSize(&self, _: u64) -> Result<()> {
        denied()
    }

    fn CopyTo(&self, _: Ref<IStream>, _: u64, _: *mut u64, _: *mut u64) -> Result<()> {
        Err(Error::from_hresult(E_NOTIMPL))
    }

    fn Commit(&self, _: &STGC) -> Result<()> {
        Ok(())
    }

    fn Revert(&self) -> Result<()> {
        Ok(())
    }

    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> Result<()> {
        Err(Error::from_hresult(STG_E_INVALIDFUNCTION))
    }

    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> Result<()> {
        Err(Error::from_hresult(STG_E_INVALIDFUNCTION))
    }

    fn Stat(&self, out: *mut STATSTG, _: &STATFLAG) -> Result<()> {
        if out.is_null() {
            return Err(Error::from_hresult(STG_E_INVALIDPOINTER));
        }
        let stat = STATSTG {
            r#type: STGTY_STREAM.0 as u32,
            cbSize: self.file.metadata()?.len(),
            grfMode: STGM_READ,
            ..Default::default()
        };
        unsafe { out.write(stat) };
        Ok(())
    }

    fn Clone(&self) -> Result<IStream> {
        let at = *self.at.lock().map_err(|_| Error::from_hresult(E_FAIL))?;
        Ok(Reader {
            file: self.file.try_clone()?,
            at: Mutex::new(at),
        }
        .into())
    }
}
