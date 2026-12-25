//! Protect private local files with the Windows user's DPAPI credentials.
//! Never permit a credential window or use the computer-wide protection scope.
use std::io;
use windows::{
    Win32::{
        Foundation::{HLOCAL, LocalFree},
        Security::Cryptography::*,
    },
    core::PCWSTR,
};

pub(crate) fn protect(data: &[u8]) -> io::Result<Vec<u8>> {
    transform(data, true)
}
pub(crate) fn unprotect(data: &[u8]) -> io::Result<Vec<u8>> {
    transform(data, false)
}

fn transform(data: &[u8], protect: bool) -> io::Result<Vec<u8>> {
    if data.is_empty() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let input = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(data.len()).map_err(|_| io::ErrorKind::InvalidInput)?,
        pbData: data.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        let result = if protect {
            CryptProtectData(
                &input,
                PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        result.map_err(io::Error::other)?;
        if out.pbData.is_null() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        Ok(bytes)
    }
}
