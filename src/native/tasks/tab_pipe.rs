//! One short-lived local byte stream for an explicit Files-to-Files drop.
//! The window message only invites the peer to connect. Verify both pipe
//! owners against the observed windows before passing any navigation data.
use super::{Surface, Target, own_image, pid, processes, visible};
use crate::files::transfer::MAX_BYTES;
use std::{
    fs::File,
    io::{self, Write},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};
use windows::{
    Win32::{Foundation::*, Storage::FileSystem::*, System::Pipes::*, UI::WindowsAndMessaging::*},
    core::HSTRING,
};

pub const INVITE: u32 = WM_APP + 44;
pub(in crate::native) static NEXT: AtomicU32 = AtomicU32::new(1);
const BUFFER: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Peer(Target);

fn files_window(hwnd: HWND) -> bool {
    let mut class = [0; 64];
    unsafe {
        let n = GetClassNameW(hwnd, &mut class) as usize;
        class[..n] == *Surface::Files.class().as_wide()
    }
}

impl Peer {
    pub fn capture(hwnd: HWND) -> Option<Self> {
        if !files_window(hwnd) || !visible(hwnd) {
            return None;
        }
        let owner = pid(hwnd);
        let (started, path) = processes::identity(owner)?;
        let own = path.is_some() && path.as_ref() == own_image();
        (own && owner == pid(hwnd)).then_some(Self(Target {
            handle: hwnd.0 as usize,
            pid: owner,
            started: Some(started),
        }))
    }

    pub fn window(self) -> Option<HWND> {
        self.0.window().filter(|&h| files_window(h))
    }

    pub fn pid(self) -> u32 {
        self.0.pid
    }
}

fn denied() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}
fn broken() -> io::Error {
    io::ErrorKind::BrokenPipe.into()
}

pub(in crate::native) fn name(pid: u32, serial: u32) -> String {
    format!(r"\\.\pipe\new_win.Files.v1.{pid}.{serial}")
}

pub(in crate::native) fn listen(serial: u32) -> io::Result<File> {
    let name = HSTRING::from(name(std::process::id(), serial));
    let handle = unsafe {
        CreateNamedPipeW(
            &name,
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            BUFFER as u32,
            1024,
            0,
            None,
        )
    };
    if handle.is_invalid() {
        return Err(io::Error::last_os_error());
    }
    // The fresh, non-inheritable server handle has a single owner.
    Ok(unsafe { File::from_raw_handle(handle.0) })
}

pub(in crate::native) fn connect(path: &str, expected: u32) -> io::Result<File> {
    let file = File::options()
        .read(true)
        .write(true)
        .security_qos_flags((SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS).0)
        .open(path)?;
    let handle = HANDLE(file.as_raw_handle());
    let mut actual = 0;
    unsafe {
        GetNamedPipeServerProcessId(handle, &mut actual)?;
    }
    if actual != expected {
        return Err(denied());
    }
    unsafe {
        SetNamedPipeHandleState(handle, Some(&PIPE_NOWAIT), None, None)?;
    }
    Ok(file)
}

// Only workers wait. Control bytes on either UI thread are non-blocking.
pub(in crate::native) struct Wait<F> {
    pub(in crate::native) until: Instant,
    pub(in crate::native) cancelled: F,
}

impl<F: Fn() -> bool> Wait<F> {
    fn check(&self) -> io::Result<()> {
        if (self.cancelled)() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if Instant::now() >= self.until {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(())
    }

    fn retry<T>(&self, mut op: impl FnMut() -> io::Result<Option<T>>) -> io::Result<T> {
        loop {
            self.check()?;
            if let Some(data) = op()? {
                return Ok(data);
            }
            std::thread::sleep(Duration::from_millis(4));
        }
    }

    pub(in crate::native) fn accept(&self, file: &File, expected: u32) -> io::Result<()> {
        let handle = HANDLE(file.as_raw_handle());
        self.retry(|| {
            match unsafe { ConnectNamedPipe(handle, None) } {
                Ok(()) => return Ok(None),
                Err(e) if e.code() == ERROR_PIPE_LISTENING.to_hresult() => return Ok(None),
                Err(e) if e.code() == ERROR_PIPE_CONNECTED.to_hresult() => {}
                Err(e) => return Err(e.into()),
            }
            let mut actual = 0;
            unsafe {
                GetNamedPipeClientProcessId(handle, &mut actual)?;
            }
            if actual != expected {
                return Err(denied());
            }
            Ok(Some(()))
        })
    }

    pub(in crate::native) fn write(&self, mut file: &File, mut bytes: &[u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            let n = self.retry(|| {
                let n = file.write(&bytes[..bytes.len().min(BUFFER)])?;
                Ok((n != 0).then_some(n))
            })?;
            bytes = &bytes[n..];
        }
        Ok(())
    }

    pub(in crate::native) fn read(&self, file: &File, mut bytes: &mut [u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            let n = self.retry(|| try_read(file, bytes))?;
            bytes = &mut bytes[n..];
        }
        Ok(())
    }
}

fn try_read(file: &File, bytes: &mut [u8]) -> io::Result<Option<usize>> {
    // File::read can map an empty nonblocking pipe to EOF. Keep the
    // native distinction between a pending response and a lost peer.
    let mut n = 0;
    let handle = HANDLE(file.as_raw_handle());
    match unsafe { ReadFile(handle, Some(bytes), Some(&mut n), None) } {
        Ok(()) if n == 0 => Err(broken()),
        Ok(()) => Ok(Some(n as usize)),
        Err(e) if e.code() == ERROR_NO_DATA.to_hresult() => Ok(None),
        Err(e) => Err(e.into()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Ready = 1,
    Commit,
    Accepted,
}

pub struct Channel {
    file: File,
    peer: Peer,
}

impl Channel {
    /// Send the point and state only after the intended window connects.
    pub fn offer(
        source: HWND,
        peer: Peer,
        point: POINT,
        bytes: &[u8],
        until: Instant,
        cancelled: impl Fn() -> bool,
    ) -> io::Result<Self> {
        let wait = Wait { until, cancelled };
        wait.check()?;
        if !(1..=MAX_BYTES).contains(&bytes.len())
            || pid(source) != std::process::id()
            || !files_window(source)
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let file = listen(serial)?;
        let target = peer.window().ok_or_else(denied)?;
        unsafe {
            PostMessageW(
                Some(target),
                INVITE,
                WPARAM(source.0 as usize),
                LPARAM(serial as isize),
            )?;
        }
        // A busy window can decline without opening the pipe. Reserve the
        // full transfer deadline for actual directory and payload work.
        Wait {
            until: until.min(Instant::now() + Duration::from_secs(2)),
            cancelled: &wait.cancelled,
        }
        .accept(&file, peer.pid())?;
        peer.window().ok_or_else(denied)?;
        wait.write(&file, &point.x.to_le_bytes())?;
        wait.write(&file, &point.y.to_le_bytes())?;
        wait.write(&file, &(bytes.len() as u32).to_le_bytes())?;
        wait.write(&file, bytes)?;
        let channel = Self { file, peer };
        wait.retry(|| channel.poll(Signal::Ready))?;
        Ok(channel)
    }

    pub fn receive(
        peer: Peer,
        serial: u32,
        until: Instant,
        cancelled: impl Fn() -> bool,
    ) -> io::Result<(Self, POINT, Vec<u8>)> {
        let wait = Wait { until, cancelled };
        wait.check()?;
        let file = connect(&name(peer.pid(), serial), peer.pid())?;
        peer.window().ok_or_else(denied)?;
        let mut word = [0; 4];
        wait.read(&file, &mut word)?;
        let x = i32::from_le_bytes(word);
        wait.read(&file, &mut word)?;
        let y = i32::from_le_bytes(word);
        wait.read(&file, &mut word)?;
        let n = u32::from_le_bytes(word) as usize;
        if !(1..=MAX_BYTES).contains(&n) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut bytes = vec![0; n];
        wait.read(&file, &mut bytes)?;
        Ok((Self { file, peer }, POINT { x, y }, bytes))
    }

    pub fn signal(&mut self, signal: Signal) -> io::Result<()> {
        self.peer.window().ok_or_else(denied)?;
        self.file.write_all(&[signal as u8])
    }

    pub fn poll(&self, expected: Signal) -> io::Result<Option<()>> {
        let mut byte = [0];
        let Some(_) = try_read(&self.file, &mut byte)? else {
            return Ok(None);
        };
        if byte[0] != expected as u8 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Some(()))
    }
}

#[cfg(test)]
mod tests;
