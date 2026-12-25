//! Keyboard state for synthetic input on this test thread only.
use std::{cell::Cell, marker::PhantomData};
use windows::{
    Win32::UI::Input::KeyboardAndMouse::{GetKeyboardState, SetKeyboardState, VIRTUAL_KEY},
    core::Result,
};

thread_local! {
    /// The one key that a test holds. Windows mixes the real buttons of the
    /// mouse into the state of a thread at any moment.
    static HELD: Cell<Option<Option<VIRTUAL_KEY>>> = const { Cell::new(None) };
}

/// Whether the test holds the key, if a guard is alive.
pub(crate) fn held(key: VIRTUAL_KEY) -> Option<bool> {
    HELD.get().map(|held| held == Some(key))
}

#[must_use = "keep the guard until the test message has been handled"]
pub(crate) struct Keys {
    saved: [u8; 256],
    before: Option<Option<VIRTUAL_KEY>>,
    // The input queue belongs to the calling thread. Never restore on another one.
    thread: PhantomData<*mut ()>,
}

impl Keys {
    pub(crate) fn plain() -> Result<Self> {
        Self::with(None)
    }

    pub(crate) fn with(modifier: Option<VIRTUAL_KEY>) -> Result<Self> {
        let mut saved = [0; 256];
        let mut state = [0; 256];
        if let Some(key) = modifier {
            state[usize::from(key.0)] = 0x80;
        }
        // Both tables have one byte per virtual key. No system input is sent.
        unsafe {
            GetKeyboardState(&mut saved)?;
            SetKeyboardState(&state)?;
        }
        Ok(Self {
            saved,
            before: HELD.replace(Some(modifier)),
            thread: PhantomData,
        })
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        HELD.set(self.before);
        let restored = unsafe { SetKeyboardState(&self.saved) };
        if !std::thread::panicking() {
            restored.expect("restore the test thread's keyboard state");
        }
    }
}

#[test]
fn plain_input_restores_a_held_key_after_nested_scopes() -> Result<()> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, VK_CONTROL, VK_LBUTTON, VK_MENU, VK_RBUTTON, VK_SHIFT,
    };
    let mut initial = [0; 256];
    unsafe { GetKeyboardState(&mut initial)? };
    for key in [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LBUTTON, VK_RBUTTON] {
        let down = || unsafe { GetKeyState(i32::from(key.0)) < 0 };
        let _outer = Keys::with(Some(key))?;
        assert!(down());
        {
            let _inner = Keys::plain()?;
            assert!(!down());
        }
        assert!(down());
    }
    let mut restored = [0; 256];
    unsafe { GetKeyboardState(&mut restored)? };
    assert_eq!(restored, initial);
    Ok(())
}
