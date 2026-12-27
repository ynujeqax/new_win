//! A menu choice belongs to the focus and input locale that opened it.
//! Never change the layout of the taskbar or a newly focused program instead.
use windows::{
    Win32::{
        Foundation::*,
        Globalization::*,
        UI::{Input::KeyboardAndMouse::*, Shell::SHLoadIndirectString, WindowsAndMessaging::*},
    },
    core::HSTRING,
};

fn locale(id: u32, field: u32) -> Option<String> {
    let mut out = [0; 128];
    let n = unsafe { GetLocaleInfoW(id, field, Some(&mut out)) };
    (n > 1).then(|| String::from_utf16_lossy(&out[..n as usize - 1]))
}

/// The text behind a reference such as "@input.dll,-5000".
pub(super) fn loaded(reference: &str) -> Option<String> {
    let mut out = [0u16; 256];
    unsafe { SHLoadIndirectString(&HSTRING::from(reference), &mut out, None) }.ok()?;
    let end = out.iter().position(|&c| c == 0)?;
    (end > 0).then(|| String::from_utf16_lossy(&out[..end]))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Layout(HKL);

impl Layout {
    #[doc(hidden)]
    pub fn sample(value: u32) -> Self {
        Self(HKL(value as i32 as isize as *mut _))
    }

    /// The layout of this thread, with which every new window begins.
    pub fn own() -> Self {
        Self(unsafe { GetKeyboardLayout(0) })
    }

    fn id(self) -> u32 {
        (self.0.0 as u32) & 0xffff
    }

    pub fn label(self) -> String {
        match self.id() & 0x3ff {
            0x22 => "УКР".into(),
            0x09 => "ENG".into(),
            _ => locale(self.id(), LOCALE_SISO639LANGNAME)
                .map(|s| s.to_uppercase())
                .unwrap_or_else(|| "—".into()),
        }
    }

    /// The language and the region in that language.
    pub fn language(self) -> String {
        let name = locale(self.id(), LOCALE_SNATIVEDISPLAYNAME).unwrap_or_else(|| self.label());
        let mut rest = name.chars();
        rest.next().map_or_else(String::new, |first| {
            first.to_uppercase().chain(rest).collect()
        })
    }

    /// The keyboard of this language, as Windows names it.
    pub fn method(self) -> String {
        let value = self.0.0 as u32;
        let read = |id: &str, name| {
            let root = r"SYSTEM\CurrentControlSet\Control\Keyboard Layouts";
            super::machine::text(&format!(r"{root}\{id}"), name)
        };
        let id = match value >> 28 {
            // A second layout of a language has a number of its own.
            // shortcut: looks under its language and English (US) only. Read all
            // keys if a layout of a third language shows its number.
            0xf => {
                let own = format!("{:04x}", (value >> 16) & 0xfff);
                [self.id(), 0x409]
                    .into_iter()
                    .flat_map(|lang| [0, 0xa000].map(|base| (base, lang)))
                    .flat_map(|(base, lang)| {
                        (0..32).map(move |n| format!("{:04x}{lang:04x}", base + n))
                    })
                    .find(|id| read(id, "Layout Id").is_some_and(|v| v.eq_ignore_ascii_case(&own)))
            }
            0xe => Some(format!("{value:08x}")),
            _ => Some(format!("{:08x}", value >> 16)),
        };
        id.and_then(|id| {
            read(&id, "Layout Display Name")
                .and_then(|v| loaded(&v))
                .or_else(|| read(&id, "Layout Text"))
        })
        .unwrap_or_else(|| format!("{value:08X}"))
    }

    pub fn available() -> Vec<Self> {
        let size = unsafe { GetKeyboardLayoutList(None) }.clamp(0, 256) as usize;
        if size == 0 {
            return Vec::new();
        }
        let mut rows = vec![HKL::default(); size];
        let n = unsafe { GetKeyboardLayoutList(Some(&mut rows)) }.max(0) as usize;
        rows.into_iter()
            .take(n)
            .filter(|v| !v.is_invalid())
            .map(Self)
            .collect()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Focus {
    window: HWND,
    thread: u32,
    pid: u32,
    pub layout: Layout,
}

/// The taskbar itself is in front, so the recipient is the one before it.
pub fn paused() -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    pid == std::process::id()
}

/// The layout of the window in front, also when nothing in it receives text.
pub fn front() -> Option<Layout> {
    let thread = unsafe { GetWindowThreadProcessId(GetForegroundWindow(), None) };
    if thread == 0 {
        return None;
    }
    let layout = unsafe { GetKeyboardLayout(thread) };
    (!layout.is_invalid()).then_some(Layout(layout))
}

impl Focus {
    pub fn current() -> Option<Self> {
        unsafe {
            let active = GetForegroundWindow();
            if active.is_invalid() {
                return None;
            }
            let mut pid = 0;
            let thread = GetWindowThreadProcessId(active, Some(&mut pid));
            if thread == 0 || pid == std::process::id() {
                return None;
            }
            let mut info = GUITHREADINFO {
                cbSize: size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            GetGUIThreadInfo(thread, &mut info).ok()?;
            let window = info.hwndFocus;
            if window.is_invalid() || GetWindowThreadProcessId(window, None) != thread {
                return None;
            }
            let layout = GetKeyboardLayout(thread);
            if layout.is_invalid() {
                return None;
            }
            Some(Self {
                window,
                thread,
                pid,
                layout: Layout(layout),
            })
        }
    }

    /// Whether the same program types with another layout than before.
    pub fn switched(self, before: Self) -> bool {
        (self.thread, self.pid) == (before.thread, before.pid) && self.layout != before.layout
    }

    /// The layout of this recipient now, also while another window is in front.
    pub fn now(self) -> Option<Layout> {
        let mut pid = 0;
        let thread = unsafe { GetWindowThreadProcessId(self.window, Some(&mut pid)) };
        if thread == 0 || (thread, pid) != (self.thread, self.pid) {
            return None;
        }
        let layout = unsafe { GetKeyboardLayout(thread) };
        (!layout.is_invalid()).then_some(Layout(layout))
    }

    /// Return to the text after a panel of the taskbar was in front.
    pub fn give_back(self) {
        if self.now().is_some() {
            unsafe {
                let _ = SetForegroundWindow(GetAncestor(self.window, GA_ROOT));
            }
        }
    }

    /// A window of this process as a recipient, for tests.
    #[doc(hidden)]
    pub fn sample(window: HWND) -> Option<Self> {
        let mut pid = 0;
        let thread = unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        let layout = Layout(unsafe { GetKeyboardLayout(thread) });
        (thread != 0).then_some(Self {
            window,
            thread,
            pid,
            layout,
        })
    }

    /// Acceptance by the recipient is checked by re-reading the next actual layout.
    pub fn request(self, next: Layout) -> bool {
        if !Layout::available().contains(&next) || self.now() != Some(self.layout) {
            return false;
        }
        if next == self.layout {
            return true;
        }
        unsafe {
            PostMessageW(
                Some(self.window),
                WM_INPUTLANGCHANGEREQUEST,
                WPARAM(0),
                LPARAM(next.0.0 as isize),
            )
            .is_ok()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn language_indicator_uses_foreground_locale_not_interface_language() {
        for (id, code) in [
            (0x0422, "УКР"),
            (0x0409, "ENG"),
            (0x0809, "ENG"),
            (0x0407, "DE"),
        ] {
            let l = Layout(HKL(id as *mut _));
            assert_eq!(l.label(), code);
        }
    }

    #[test]
    fn every_layout_has_a_language_and_the_name_of_its_keyboard() {
        let named = |id: u32| {
            let l = Layout::sample(id);
            (l.language(), l.method())
        };
        let (language, method) = named(0x0409_0409);
        assert!(language.starts_with("English ("), "{language}");
        assert!(!method.contains("0409"), "{method}");
        let (language, enhanced) = named(0xf0a8_0422);
        assert!(language.starts_with("Українська"), "{language}");
        assert_ne!(enhanced, "F0A80422");
        assert_ne!(enhanced, named(0x0422_0422).1);
        // An unknown keyboard is named by its number.
        assert_eq!(named(0xffff_0409).1, "FFFF0409");
    }
}
