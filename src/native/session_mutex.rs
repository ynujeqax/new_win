//! Short-lived locks for work shared by separate processes in one logon session.
use super::processes::OwnedHandle;
use windows::{
    Win32::{
        Foundation::*,
        System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
    },
    core::{Error, HSTRING, Result},
};

pub(super) struct SessionMutex {
    handle: OwnedHandle,
}

impl SessionMutex {
    pub(super) fn acquire(name: &str, timeout_ms: u32) -> Result<Self> {
        let handle = OwnedHandle(unsafe { CreateMutexW(None, false, &HSTRING::from(name))? });
        match unsafe { WaitForSingleObject(handle.0, timeout_ms) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Self { handle }),
            WAIT_TIMEOUT => Err(Error::from_hresult(ERROR_TIMEOUT.to_hresult())),
            _ => Err(Error::from_thread()),
        }
    }
}

impl Drop for SessionMutex {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.handle.0);
        }
    }
}
