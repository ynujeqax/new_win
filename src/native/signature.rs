//! Who signed a program. Only this computer is asked: nothing is downloaded and
//! a revoked certificate is not noticed. A valid signature does not mean that
//! the program is harmless.
use std::{
    collections::HashMap,
    fs::File,
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    sync::Mutex,
};
use windows::{
    Win32::{
        Foundation::*,
        Security::{
            Cryptography::{
                CERT_NAME_SIMPLE_DISPLAY_TYPE,
                Catalog::{
                    CATALOG_INFO, CryptCATAdminAcquireContext2,
                    CryptCATAdminCalcHashFromFileHandle2, CryptCATAdminEnumCatalogFromHash,
                    CryptCATAdminReleaseCatalogContext, CryptCATAdminReleaseContext,
                    CryptCATCatalogInfoFromContext,
                },
                CertGetNameStringW,
            },
            WinTrust::*,
        },
        Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle},
        System::{
            IO::DeviceIoControl,
            Ioctl::{FSCTL_READ_FILE_USN_DATA, USN_RECORD_V2},
        },
    },
    core::{HRESULT, HSTRING, PCWSTR, w},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
    Valid,
    Invalid,
    Missing,
    /// The file could not be read or the check could not be finished here.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    pub trust: Trust,
    /// Known only for a valid signature. Anything else could be a false name.
    pub publisher: Option<String>,
}

fn trust(code: i32) -> Trust {
    match HRESULT(code) {
        S_OK => Trust::Valid,
        TRUST_E_NOSIGNATURE | TRUST_E_SUBJECT_FORM_UNKNOWN => Trust::Missing,
        // The missing certificate could be found only in the network.
        CERT_E_CHAINING => Trust::Unknown,
        // The certificate and the cryptography errors.
        HRESULT(code) if matches!(code as u32 >> 16, 0x800b | 0x8009) => Trust::Invalid,
        _ => Trust::Unknown,
    }
}

fn verify(choice: WINTRUST_DATA_UNION_CHOICE, subject: WINTRUST_DATA_0) -> Signature {
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: choice,
        Anonymous: subject,
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // No window belongs to the check.
    let nobody = HWND(INVALID_HANDLE_VALUE.0);
    unsafe {
        let trust = trust(WinVerifyTrust(nobody, &mut action, (&raw mut data).cast()));
        let publisher = (trust == Trust::Valid)
            .then(|| publisher(data.hWVTStateData))
            .flatten();
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(nobody, &mut action, (&raw mut data).cast());
        Signature { trust, publisher }
    }
}

unsafe fn publisher(state: HANDLE) -> Option<String> {
    unsafe {
        let data = WTHelperProvDataFromStateData(state);
        if data.is_null() {
            return None;
        }
        let signer = WTHelperGetProvSignerFromChain(data, 0, false, 0).as_ref()?;
        if signer.csCertChain == 0 {
            return None;
        }
        let certificate = signer.pasCertChain.as_ref()?.pCert;
        if certificate.is_null() {
            return None;
        }
        let mut name = [0; 256];
        let kind = CERT_NAME_SIMPLE_DISPLAY_TYPE;
        let n = CertGetNameStringW(certificate, kind, 0, None, Some(&mut name)) as usize;
        let name = String::from_utf16_lossy(&name[..n.saturating_sub(1)]);
        (!name.trim().is_empty()).then(|| name.trim().to_owned())
    }
}

struct Admin(isize);
impl Drop for Admin {
    fn drop(&mut self) {
        unsafe {
            let _ = CryptCATAdminReleaseContext(self.0, 0);
        }
    }
}

/// Most files of Windows have their signatures in separate catalogs.
fn in_catalog(path: &HSTRING, file: HANDLE, algorithm: PCWSTR) -> Option<Signature> {
    unsafe {
        let mut admin = 0;
        CryptCATAdminAcquireContext2(&mut admin, None, algorithm, None, None).ok()?;
        let admin = Admin(admin);
        let mut size = 0;
        let _ = CryptCATAdminCalcHashFromFileHandle2(admin.0, file, &mut size, None, None);
        let mut hash = vec![0; size as usize];
        let start = Some(hash.as_mut_ptr());
        CryptCATAdminCalcHashFromFileHandle2(admin.0, file, &mut size, start, None).ok()?;
        let catalog = CryptCATAdminEnumCatalogFromHash(admin.0, &hash, None, None);
        if catalog == 0 {
            return None;
        }
        let mut info = CATALOG_INFO {
            cbStruct: size_of::<CATALOG_INFO>() as u32,
            ..Default::default()
        };
        let found = CryptCATCatalogInfoFromContext(catalog, &mut info, 0);
        let answer = found.ok().map(|()| {
            let tag: String = hash.iter().map(|b| format!("{b:02X}")).collect();
            let tag = HSTRING::from(tag);
            let mut member = WINTRUST_CATALOG_INFO {
                cbStruct: size_of::<WINTRUST_CATALOG_INFO>() as u32,
                pcwszCatalogFilePath: PCWSTR(info.wszCatalogFile.as_ptr()),
                pcwszMemberTag: PCWSTR(tag.as_ptr()),
                pcwszMemberFilePath: PCWSTR(path.as_ptr()),
                hMemberFile: file,
                pbCalculatedFileHash: hash.as_mut_ptr(),
                cbCalculatedFileHash: size,
                hCatAdmin: admin.0,
                ..Default::default()
            };
            let subject = WINTRUST_DATA_0 {
                pCatalog: &mut member,
            };
            verify(WTD_CHOICE_CATALOG, subject)
        });
        let _ = CryptCATAdminReleaseCatalogContext(admin.0, catalog, 0);
        answer
    }
}

/// Which content a file has: its disk, its number there, its size, the time of
/// the last change and the place of that change in the journal of the disk. A
/// program can set the time back, but not the place in the journal. None where
/// the disk has no such journal.
fn content(file: HANDLE) -> Option<[u64; 5]> {
    let mut about = BY_HANDLE_FILE_INFORMATION::default();
    // The record ends with the name of the file.
    let mut record = [0u64; 80];
    let mut got = 0;
    let usn = unsafe {
        GetFileInformationByHandle(file, &mut about).ok()?;
        let (code, size) = (FSCTL_READ_FILE_USN_DATA, size_of_val(&record) as u32);
        let to = Some(record.as_mut_ptr().cast());
        DeviceIoControl(file, code, None, 0, to, size, Some(&mut got), None).ok()?;
        let record = &*record.as_ptr().cast::<USN_RECORD_V2>();
        (got as usize >= size_of::<USN_RECORD_V2>() && record.MajorVersion == 2)
            .then_some(record.Usn)?
    };
    let long = |high: u32, low: u32| u64::from(high) << 32 | u64::from(low);
    let time = about.ftLastWriteTime;
    (usn != 0).then_some([
        about.dwVolumeSerialNumber.into(),
        long(about.nFileIndexHigh, about.nFileIndexLow),
        long(about.nFileSizeHigh, about.nFileSizeLow),
        long(time.dwHighDateTime, time.dwLowDateTime),
        usn as u64,
    ])
}

type Checked = ([u64; 5], Signature);
/// The files with a valid signature and what they contained then. Any other
/// answer is not kept: a catalog can still come for the same file.
static VALID: Mutex<Option<HashMap<PathBuf, Checked>>> = Mutex::new(None);

/// Reads the whole file, so call it from a worker. A file that has not changed
/// since it was found valid is not read again.
pub fn read(path: &Path) -> Signature {
    // One handle for all steps, so they are about the same file.
    let Ok(file) = File::open(path) else {
        return Signature {
            trust: Trust::Unknown,
            publisher: None,
        };
    };
    let handle = HANDLE(file.as_raw_handle());
    let before = content(handle);
    if let Some(before) = before
        && let Ok(valid) = VALID.lock()
        && let Some((content, found)) = valid.as_ref().and_then(|all| all.get(path))
        && *content == before
    {
        return found.clone();
    }
    let found = check(path, handle);
    if let Some(before) = before
        && found.trust == Trust::Valid
        && content(handle) == Some(before)
        && let Ok(mut valid) = VALID.lock()
    {
        let all = valid.get_or_insert_default();
        all.insert(path.into(), (before, found.clone()));
    }
    found
}

fn check(path: &Path, handle: HANDLE) -> Signature {
    let path = HSTRING::from(path);
    let mut subject = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(path.as_ptr()),
        hFile: handle,
        ..Default::default()
    };
    let own = verify(
        WTD_CHOICE_FILE,
        WINTRUST_DATA_0 {
            pFile: &mut subject,
        },
    );
    if own.trust != Trust::Missing {
        return own;
    }
    in_catalog(&path, handle, w!("SHA256"))
        .or_else(|| in_catalog(&path, handle, w!("SHA1")))
        .unwrap_or(own)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_signature_differs_from_a_wrong_and_an_unknown_one() {
        assert_eq!(trust(0), Trust::Valid);
        assert_eq!(trust(TRUST_E_NOSIGNATURE.0), Trust::Missing);
        assert_eq!(trust(TRUST_E_BAD_DIGEST.0), Trust::Invalid);
        assert_eq!(trust(CERT_E_UNTRUSTEDROOT.0), Trust::Invalid);
        assert_eq!(trust(CERT_E_CHAINING.0), Trust::Unknown);
        assert_eq!(trust(E_ACCESSDENIED.0), Trust::Unknown);
    }

    #[test]
    fn windows_files_are_signed_and_a_changed_copy_is_not_trusted() {
        // Signed in a catalog and in the file itself.
        for name in [r"C:\Windows\System32\cmd.exe", r"C:\Windows\explorer.exe"] {
            let found = read(Path::new(name));
            assert_eq!(found.trust, Trust::Valid, "{name}");
            assert!(found.publisher.unwrap().contains("Microsoft"), "{name}");
        }
        let copy = std::env::temp_dir().join(format!("new_win-sign-{}.exe", std::process::id()));
        let mut bytes = std::fs::read(r"C:\Windows\explorer.exe").unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 1;
        std::fs::write(&copy, bytes).unwrap();
        let changed = read(&copy);
        std::fs::remove_file(&copy).unwrap();
        assert_ne!(changed.trust, Trust::Valid);
        assert_eq!(changed.publisher, None);
        assert_eq!(read(&copy).trust, Trust::Unknown);
        // The same size and the same time do not hide a change.
        std::fs::copy(r"C:\Windows\explorer.exe", &copy).unwrap();
        assert_eq!(read(&copy).trust, Trust::Valid);
        assert_eq!(read(&copy).trust, Trust::Valid);
        let file = File::options().read(true).write(true).open(&copy).unwrap();
        let time = file.metadata().unwrap().modified().unwrap();
        std::os::windows::fs::FileExt::seek_write(&file, b"!", middle as u64).unwrap();
        file.set_modified(time).unwrap();
        drop(file);
        let changed = read(&copy);
        std::fs::remove_file(&copy).unwrap();
        assert_ne!(changed.trust, Trust::Valid);
        let own = read(&std::env::current_exe().unwrap());
        assert_eq!(own.trust, Trust::Missing);
    }
}
