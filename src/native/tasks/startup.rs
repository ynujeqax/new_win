//! Serialize discovery and initial HWND creation, never a message loop.
//! The mutex is scoped to one logon session. Its lifetime does not replace
//! the executable identity check on every global window lookup.
use super::Surface;
use crate::native::session_mutex::SessionMutex;
use windows::core::Result;

pub struct Startup {
    _guard: SessionMutex,
}

impl Startup {
    pub fn enter(surface: Surface) -> Result<Self> {
        Self::acquire(&format!(r"Local\new_win.{surface:?}.startup"), 5000)
    }
    fn acquire(name: &str, timeout: u32) -> Result<Self> {
        Ok(Self {
            _guard: SessionMutex::acquire(name, timeout)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::ERROR_TIMEOUT;
    #[test]
    fn second_launcher_waits_only_until_hwnd_creation_is_complete() -> Result<()> {
        let name = format!(r"Local\new_win.test.{}", std::process::id());
        let guard = Startup::acquire(&name, 0)?;
        let try_other_thread = || {
            std::thread::scope(|s| {
                s.spawn(|| Startup::acquire(&name, 10).map(|_| ()))
                    .join()
                    .unwrap()
            })
        };
        assert_eq!(
            try_other_thread().unwrap_err().code(),
            ERROR_TIMEOUT.to_hresult()
        );
        drop(guard);
        try_other_thread()
    }
}
