//! Who signed a program. Only this computer is asked: nothing is downloaded and
//! a revoked certificate is not noticed. A valid signature does not mean that
//! the program is harmless.
use std::{fs::File, os::windows::io::AsRawHandle, path::Path};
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

/// Reads the whole file, so call it from a worker.
pub fn read(path: &Path) -> Signature {
    // One handle for all steps, so they are about the same file.
    let Ok(file) = File::open(path) else {
        return Signature {
            trust: Trust::Unknown,
            publisher: None,
        };
    };
    let handle = HANDLE(file.as_raw_handle());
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
        let own = read(&std::env::current_exe().unwrap());
        assert_eq!(own.trust, Trust::Missing);
    }
}
