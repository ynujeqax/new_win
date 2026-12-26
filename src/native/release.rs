//! Asks GitHub for a newer new_win and loads its installer. Only the button for
//! it leads here, nothing asks by itself.
use super::{local::origin, setup, shell};
use std::{
    ffi::c_void,
    fs::{self, File},
    io::{self, Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::PathBuf,
    process::Command,
};
use windows::{
    Data::Json::JsonObject,
    Win32::{Networking::WinHttp::*, Storage::FileSystem::FILE_SHARE_READ},
    core::{HSTRING, PCWSTR, w},
};

/// Where a person sees the same.
pub const PAGE: &str = "https://github.com/ynujeqax/new_win/releases/latest";
const SITE: &str = "https://github.com";
const FILES: &str = "/ynujeqax/new_win/releases/download/";
const SETUP: &str = "new_win-setup-x64.exe";
/// Far more than an answer and an installer take.
const LONGEST: u64 = 1 << 20;
const LARGEST: u64 = 200 << 20;

pub struct Release {
    pub number: String,
    /// None when only a person can judge what is on the page.
    pub setup: Option<Setup>,
}

pub struct Setup {
    path: String,
    pub size: u64,
    sum: String,
}

/// Nobody can change the file while this lives.
pub struct Installer {
    _held: File,
    path: PathBuf,
}

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> io::Result<Self> {
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(raw))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// The request goes before what it was made from.
struct Answer(Handle, #[allow(dead_code)] [Handle; 2]);

impl Read for Answer {
    fn read(&mut self, part: &mut [u8]) -> io::Result<usize> {
        let mut read = 0;
        let size = part.len().min(1 << 20) as u32;
        unsafe { WinHttpReadData(self.0.0, part.as_mut_ptr().cast(), size, &mut read)? };
        Ok(read as usize)
    }
}

/// Windows checks the certificate and follows no way out of HTTPS.
fn ask(host: PCWSTR, path: &str) -> io::Result<Answer> {
    unsafe {
        let proxy = WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY;
        let session = Handle::new(WinHttpOpen(w!("new_win"), proxy, None, None, 0))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 20_000)?;
        let port = INTERNET_DEFAULT_HTTPS_PORT;
        let line = Handle::new(WinHttpConnect(session.0, host, port, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            line.0,
            w!("GET"),
            &HSTRING::from(path),
            None,
            None,
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
        let (mut status, mut size) = (0u32, 4);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            None,
            Some((&raw mut status).cast()),
            &mut size,
            std::ptr::null_mut(),
        )?;
        if status != 200 {
            return Err(io::Error::other(format!("GitHub: {status}")));
        }
        Ok(Answer(request, [line, session]))
    }
}

/// No way to the site, which is no fault of new_win.
pub fn offline(error: &io::Error) -> bool {
    matches!(
        setup::code(error).0,
        ERROR_WINHTTP_TIMEOUT
            | ERROR_WINHTTP_NAME_NOT_RESOLVED
            | ERROR_WINHTTP_CANNOT_CONNECT
            | ERROR_WINHTTP_CONNECTION_ERROR
    )
}

fn number(text: &str) -> Option<[u32; 3]> {
    let parts: Option<Vec<_>> = text.split('.').map(|part| part.parse().ok()).collect();
    parts?.try_into().ok()
}

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn parse(text: &str) -> io::Result<Release> {
    let all = JsonObject::Parse(&HSTRING::from(text))?;
    let tag = all.GetNamedString(&"tag_name".into())?.to_string();
    let tag = tag.strip_prefix('v').unwrap_or(&tag);
    number(tag).ok_or_else(invalid)?;
    let find = || -> windows::core::Result<Option<Setup>> {
        for file in all.GetNamedArray(&"assets".into())? {
            let file = file.GetObject()?;
            let word = |name: &str| file.GetNamedString(&name.into()).map(|s| s.to_string());
            if word("name")? != SETUP {
                continue;
            }
            let (address, sum) = (word("browser_download_url")?, word("digest")?);
            let path = address.strip_prefix(SITE).filter(|p| p.starts_with(FILES));
            let sum = sum.strip_prefix("sha256:").filter(|sum| sum.len() == 64);
            let size = file.GetNamedNumber(&"size".into())? as u64;
            return Ok(path
                .zip(sum)
                .filter(|_| size <= LARGEST)
                .map(|(path, sum)| Setup {
                    path: path.into(),
                    size,
                    sum: sum.into(),
                }));
        }
        Ok(None)
    };
    Ok(Release {
        number: tag.into(),
        // An older release has no sums.
        setup: find().unwrap_or_default(),
    })
}

/// The newest release, or None when this is it.
pub fn newer() -> io::Result<Option<Release>> {
    if cfg!(feature = "test-profile") {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let mut text = String::new();
    let path = "/repos/ynujeqax/new_win/releases/latest";
    ask(w!("api.github.com"), path)?
        .take(LONGEST)
        .read_to_string(&mut text)?;
    let found = parse(&text)?;
    let own = number(env!("CARGO_PKG_VERSION"));
    Ok(Some(found).filter(|found| number(&found.number) > own))
}

fn place() -> io::Result<PathBuf> {
    Ok(shell::data_dir()?.join("update").join(SETUP))
}

/// Takes away the installer of the last update, which could not do it itself.
pub fn forget() {
    if let Ok(path) = place()
        && fs::remove_file(&path).is_ok()
        && let Some(folder) = path.parent()
    {
        let _ = fs::remove_dir(folder);
    }
}

impl Setup {
    /// `told` hears how much of a hundred is here.
    pub fn load(&self, told: impl FnMut(u64)) -> io::Result<Installer> {
        self.keep(ask(w!("github.com"), &self.path)?, told)
    }

    fn keep(&self, from: impl Read, mut told: impl FnMut(u64)) -> io::Result<Installer> {
        let path = place()?;
        fs::create_dir_all(path.with_file_name(""))?;
        let (mut from, mut file) = (from.take(self.size + 1), File::create(&path)?);
        let (mut part, mut done, mut last) = (vec![0; 64 << 10], 0, 0);
        loop {
            let n = from.read(&mut part)?;
            if n == 0 {
                break;
            }
            file.write_all(&part[..n])?;
            done += n as u64;
            let now = (done * 100 / self.size.max(1)).min(100);
            if now != last {
                last = now;
                told(now);
            }
        }
        drop(file);
        // What is checked is what runs: from here on nobody can write there.
        let mut held = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(&path)?;
        let sum = origin::hash(&mut held, |_| true)?;
        let sum = sum.map(|byte| format!("{byte:02x}")).concat();
        if done != self.size || !sum.eq_ignore_ascii_case(&self.sum) {
            drop(held);
            forget();
            return Err(invalid());
        }
        Ok(Installer { _held: held, path })
    }
}

impl Installer {
    pub fn start(self) -> io::Result<()> {
        // Nobody can remove a folder that a process works in.
        let mut command = Command::new(&self.path);
        command.current_dir(shell::profile()?).spawn().map(drop)
    }
}

/// Whether the installer renews this very program. Another copy stays with the
/// one who put it there.
pub fn renewable() -> bool {
    let own = std::env::current_exe().ok();
    let own = own.as_deref().and_then(|own| own.parent());
    own.zip(setup::installed())
        .is_some_and(|(own, folder)| setup::same(own, &folder))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUM: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn answer(tag: &str, address: &str, sum: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","body":"\"tag_name\":\"v9.9.9\"","assets":[
            {{"name":"new_win.exe","size":1,"digest":null,"browser_download_url":"x"}},
            {{"name":"{SETUP}","size":3,"digest":"{sum}","browser_download_url":"{address}"}}]}}"#
        )
    }

    #[test]
    fn only_a_checked_installer_of_the_own_page_is_taken() {
        let good = format!("{SITE}{FILES}v2.10.0/{SETUP}");
        let digest = format!("sha256:{SUM}");
        let found = parse(&answer("v2.10.0", &good, &digest)).unwrap();
        assert_eq!(found.number, "2.10.0");
        assert!(number("2.10.0") > number("2.9.9") && number("2.2") < number("0.0.1"));
        let setup = found.setup.unwrap();
        let mut heard = Vec::new();
        let made = setup.keep(&b"abc"[..], |n| heard.push(n)).unwrap();
        assert!(heard == [100] && fs::write(&made.path, "other").is_err());
        assert_eq!(fs::read(&made.path).unwrap(), b"abc");
        drop(made);
        // Another file, a part of it and more than was promised.
        for bad in [&b"abd"[..], b"ab", b"abcd"] {
            assert!(setup.keep(bad, |_| {}).is_err());
            assert!(!place().unwrap().exists());
        }

        let other = "https://example.com/ynujeqax/new_win/releases/download/a.exe";
        for (address, sum) in [(other, &*digest), (&good, ""), (&good, "md5:1")] {
            let found = parse(&answer("v3.0.0", address, sum)).unwrap();
            assert!(found.setup.is_none(), "{address} {sum}");
        }
        assert!(parse(&answer("nightly", &good, &digest)).is_err());
        assert!(parse("<html>").is_err());
    }

    /// Goes to GitHub, so it runs only when it is called by its name.
    #[test]
    #[ignore = "needs the network"]
    fn github_answers() {
        let mut text = String::new();
        let path = "/repos/ynujeqax/new_win/releases/latest";
        let mut from = ask(w!("api.github.com"), path).unwrap();
        from.read_to_string(&mut text).unwrap();
        let found = parse(&text).unwrap();
        let setup = found.setup.unwrap();
        println!("{} {} {}", found.number, setup.size, setup.sum);
        drop(setup.load(|_| {}).unwrap());
        forget();
        let missing = ask(w!("github.com"), "/ynujeqax/new_win/nothing").err();
        assert_eq!(missing.unwrap().to_string(), "GitHub: 404");
        let nowhere = ask(w!("new-win.invalid"), "/").err().unwrap();
        assert!(offline(&nowhere), "{nowhere}");
    }
}
