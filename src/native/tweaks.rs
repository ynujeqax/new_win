//! Settings of Windows that people look for after an installation, in one list.
//! Each one belongs to the current user, needs no administrator rights and goes
//! back with the same switch. Whatever is read here is the state of Windows
//! itself. This program keeps only what stood there before a switch.
use super::{
    machine::number_of,
    shell::data_dir,
    startup::{create, put},
};
use crate::storage::{PrivateStore, Saved, Shared};
use std::{collections::BTreeMap, ffi::c_void, io};
use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, LPARAM, WPARAM},
        System::Registry::{
            HKEY_CURRENT_USER, REG_DWORD, REG_OPTION_NON_VOLATILE, RegDeleteKeyValueW,
        },
        UI::{
            Accessibility::{SKF_HOTKEYACTIVE, STICKYKEYS, STICKYKEYS_FLAGS},
            Shell::{
                SHELLSTATEA, SHGetSetSettings, SSF_MASK, SSF_SHOWALLOBJECTS, SSF_SHOWEXTENSIONS,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, HSTRING},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tweak {
    DarkApps,
    Transparency,
    Animation,
    Acceleration,
    /// Five presses of Shift turn on Sticky Keys.
    StickyKeys,
    GameMode,
    /// The last moments of a game are always being recorded.
    Recording,
    Extensions,
    Hidden,
    /// Windows Explorer begins with This PC and not with its home page.
    ThisPc,
    Tips,
    AdvertisingId,
    /// Offers after the diagnostic data.
    Tailored,
}

use Tweak::*;

impl Tweak {
    pub const ALL: [Self; 13] = [
        DarkApps,
        Transparency,
        Animation,
        Acceleration,
        StickyKeys,
        GameMode,
        Recording,
        Extensions,
        Hidden,
        ThisPc,
        Tips,
        AdvertisingId,
        Tailored,
    ];
}

/// Test builds never change Windows. All that they switch are numbers below a
/// key that nothing else reads.
const TEST: bool = cfg!(any(test, feature = "test-profile"));
const ROOT: &str = if TEST {
    r"Software\new_win-test-profile\Tweaks"
} else {
    "Software"
};

/// Numbers in the registry that say the same thing.
struct Numbers {
    key: &'static str,
    names: &'static [&'static str],
    on: u32,
    off: u32,
    /// What Windows does without them.
    usual: bool,
}

/// What Windows shows by itself: on the lock screen, in Start, in its settings
/// and after an update, and the apps that it installs unasked.
const TIPS: &[&str] = &[
    "SubscribedContent-310093Enabled",
    "SubscribedContent-338387Enabled",
    "SubscribedContent-338388Enabled",
    "SubscribedContent-338389Enabled",
    "SubscribedContent-338393Enabled",
    "SubscribedContent-353694Enabled",
    "SubscribedContent-353696Enabled",
    "SoftLandingEnabled",
    "SystemPaneSuggestionsEnabled",
    "SilentInstalledAppsEnabled",
];

/// The numbers behind a line, None for one that Windows does not have.
type Values = Vec<Option<u32>>;

/// What stood there the last time when a line was on and when it was off, noted
/// before a switch. Several numbers can be behind one line, and its two states
/// do not tell all of them apart.
#[derive(Clone, Debug, Default, PartialEq)]
struct Before(BTreeMap<String, Values>);

const HEADER: &str = "new_win.tweaks.v1";

impl Saved for Before {
    const FILE: PrivateStore<Self> = PrivateStore {
        name: "tweaks.v1",
        lock: "tweaks.lock",
        limit: 16 * 1024,
        encode,
        decode,
    };
}

fn encode(before: &Before) -> String {
    let word = |value: &Option<u32>| value.map_or("\t-".into(), |n| format!("\t{n}"));
    let line = |(name, values): (&String, &Values)| {
        let words: String = values.iter().map(word).collect();
        format!("{name}{words}\n")
    };
    let lines: String = before.0.iter().map(line).collect();
    format!("{HEADER}\n{lines}")
}

fn decode(bytes: &[u8]) -> io::Result<Before> {
    let word = |word: &str| match word {
        "-" => Some(None),
        number => number.parse().ok().map(Some),
    };
    let line = |line: &str| {
        let mut words = line.split('\t');
        let name = words.next()?.to_owned();
        Some((name, words.map(word).collect::<Option<Values>>()?))
    };
    let read = |text: &str| {
        let before = Before(text.lines().skip(1).map(line).collect::<Option<_>>()?);
        // Also checks the header and that nothing was left out.
        (encode(&before) == text).then_some(before)
    };
    let text = std::str::from_utf8(bytes).ok();
    text.and_then(read).ok_or(io::ErrorKind::InvalidData.into())
}

impl Tweak {
    /// None is a setting that only a function of Windows changes at once.
    fn numbers(self) -> Option<Numbers> {
        const THEME: &str = r"Microsoft\Windows\CurrentVersion\Themes\Personalize";
        let one = |key, names, usual| Numbers {
            key,
            names,
            on: 1,
            off: 0,
            usual,
        };
        Some(match self {
            GameMode => one(r"Microsoft\GameBar", &["AutoGameModeEnabled"], true),
            Recording => one(
                r"Microsoft\Windows\CurrentVersion\GameDVR",
                &["HistoricalCaptureEnabled"],
                false,
            ),
            DarkApps => Numbers {
                on: 0,
                off: 1,
                ..one(THEME, &["AppsUseLightTheme"], false)
            },
            Transparency => one(THEME, &["EnableTransparency"], true),
            ThisPc => Numbers {
                off: 2,
                ..one(
                    r"Microsoft\Windows\CurrentVersion\Explorer\Advanced",
                    &["LaunchTo"],
                    false,
                )
            },
            Tips => one(
                r"Microsoft\Windows\CurrentVersion\ContentDeliveryManager",
                TIPS,
                true,
            ),
            AdvertisingId => one(
                r"Microsoft\Windows\CurrentVersion\AdvertisingInfo",
                &["Enabled"],
                true,
            ),
            Tailored => one(
                r"Microsoft\Windows\CurrentVersion\Privacy",
                &["TailoredExperiencesWithDiagnosticDataEnabled"],
                true,
            ),
            Acceleration if TEST => one("System", &["Acceleration"], true),
            StickyKeys if TEST => one("System", &["StickyKeys"], true),
            Animation if TEST => one("System", &["Animation"], true),
            Extensions if TEST => one("System", &["Extensions"], false),
            Hidden if TEST => one("System", &["Hidden"], false),
            Acceleration | StickyKeys | Animation | Extensions | Hidden => return None,
        })
    }

    pub fn is_on(self) -> io::Result<bool> {
        Ok(self.says(&self.values(ROOT)?))
    }

    /// Fails unless Windows then says the same.
    pub fn switch(self, on: bool) -> io::Result<()> {
        self.turn(ROOT, &Shared::new(data_dir()?), on)?;
        if self.is_on()? != on {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if !TEST && let Some((action, area)) = self.news() {
            // A window that does not answer must not hold this one.
            std::thread::Builder::new()
                .name("new_win-settings".into())
                .spawn(move || announce(action, area))?;
        }
        Ok(())
    }

    /// The state in which this line was before comes back as it was. Another
    /// one that it was never in gets the usual numbers.
    fn turn(self, root: &str, store: &Shared<Before>, on: bool) -> io::Result<()> {
        let now = self.values(root)?;
        if self.says(&now) == on {
            return Ok(());
        }
        let mut wanted = self.plain(on);
        let name = |on: bool| format!("{self:?} {}", if on { "on" } else { "off" });
        store.change(|before| {
            before.0.insert(name(!on), now);
            let fits = |old: &&Values| old.len() == wanted.len() && self.says(old) == on;
            if let Some(old) = before.0.get(&name(on)).filter(fits) {
                wanted.clone_from(old);
            }
        })?;
        self.set(root, &wanted)
    }

    fn values(self, root: &str) -> io::Result<Values> {
        if let Some(n) = self.numbers() {
            let key = format!(r"{root}\{}", n.key);
            let value = |name: &&str| number_of(HKEY_CURRENT_USER, &key, name);
            return Ok(n.names.iter().map(value).collect());
        }
        self.asked()
    }

    /// Only for the lines without numbers of their own.
    fn asked(self) -> io::Result<Values> {
        Ok(match self {
            Acceleration => mouse()?.map(|n| Some(n as u32)).into(),
            StickyKeys => {
                let on = sticky()?.dwFlags.contains(SKF_HOTKEYACTIVE);
                vec![Some(on.into())]
            }
            Animation => {
                let mut on = BOOL::default();
                get(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast())?;
                let mut windows = minimizing(0);
                get(SPI_GETANIMATION, windows.cbSize, (&raw mut windows).cast())?;
                vec![Some(on.as_bool().into()), Some(windows.iMinAnimate as u32)]
            }
            _ => vec![Some(shell(None, self.bit()).into())],
        })
    }

    fn says(self, values: &[Option<u32>]) -> bool {
        match self.numbers() {
            Some(n) => values.iter().any(|v| v.map_or(n.usual, |now| now == n.on)),
            // The last one of the mouse is the speed, before it are thresholds.
            None if self == Acceleration => values.last() != Some(&Some(0)),
            None => values.first() != Some(&Some(0)),
        }
    }

    fn plain(self, on: bool) -> Values {
        match self.numbers() {
            Some(n) => vec![Some(if on { n.on } else { n.off }); n.names.len()],
            // The numbers of Windows itself: two thresholds and the speed.
            None if self == Acceleration => (if on { [6, 10, 1] } else { [0; 3] }).map(Some).into(),
            None if self == Animation => vec![Some(on.into()); 2],
            None => vec![Some(on.into())],
        }
    }

    fn set(self, root: &str, values: &[Option<u32>]) -> io::Result<()> {
        if let Some(n) = self.numbers() {
            return write(root, &n, values);
        }
        let number = |n: usize| values.get(n).copied().flatten().unwrap_or(0);
        let on = number(0) != 0;
        match self {
            Acceleration => {
                let mut speeds: [i32; 3] = std::array::from_fn(|n| number(n) as i32);
                set(SPI_SETMOUSE, 0, speeds.as_mut_ptr().cast())
            }
            StickyKeys => {
                let mut keys = sticky()?;
                keys.dwFlags = STICKYKEYS_FLAGS(match on {
                    true => keys.dwFlags.0 | SKF_HOTKEYACTIVE.0,
                    false => keys.dwFlags.0 & !SKF_HOTKEYACTIVE.0,
                });
                let size = keys.cbSize;
                set(SPI_SETSTICKYKEYS, size, (&raw mut keys).cast())
            }
            Animation => {
                // The value itself stands in place of an address.
                let value = std::ptr::without_provenance_mut(usize::from(on));
                set(SPI_SETCLIENTAREAANIMATION, 0, value)?;
                let mut windows = minimizing(number(1) as i32);
                set(SPI_SETANIMATION, windows.cbSize, (&raw mut windows).cast())
            }
            _ => {
                shell(Some(on), self.bit());
                Ok(())
            }
        }
    }

    fn bit(self) -> SSF_MASK {
        match self {
            Hidden => SSF_SHOWALLOBJECTS,
            _ => SSF_SHOWEXTENSIONS,
        }
    }

    /// What other programs have to hear about.
    fn news(self) -> Option<(SYSTEM_PARAMETERS_INFO_ACTION, &'static str)> {
        let none = SYSTEM_PARAMETERS_INFO_ACTION::default();
        Some(match self {
            Acceleration => (SPI_SETMOUSE, ""),
            StickyKeys => (SPI_SETSTICKYKEYS, ""),
            Animation => (SPI_SETCLIENTAREAANIMATION, ""),
            DarkApps | Transparency => (none, "ImmersiveColorSet"),
            Extensions | Hidden => (none, "ShellState"),
            _ => return None,
        })
    }
}

fn write(root: &str, n: &Numbers, values: &[Option<u32>]) -> io::Result<()> {
    let path = format!(r"{root}\{}", n.key);
    let key = create(&path, REG_OPTION_NON_VOLATILE)?;
    n.names.iter().zip(values).try_for_each(|(name, value)| {
        let Some(value) = value else {
            let (path, name) = (HSTRING::from(&path), HSTRING::from(*name));
            let done = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &path, &name) };
            let gone = done == ERROR_FILE_NOT_FOUND;
            return if gone { Ok(()) } else { Ok(done.ok()?) };
        };
        put(&key, name, REG_DWORD, &value.to_le_bytes())
    })
}

/// Of windows that become small or large.
fn minimizing(on: i32) -> ANIMATIONINFO {
    ANIMATIONINFO {
        cbSize: size_of::<ANIMATIONINFO>() as u32,
        iMinAnimate: on,
    }
}

fn get(action: SYSTEM_PARAMETERS_INFO_ACTION, size: u32, data: *mut c_void) -> io::Result<()> {
    Ok(unsafe { SystemParametersInfoW(action, size, Some(data), Default::default()) }?)
}

/// Also for the next sign-in.
fn set(action: SYSTEM_PARAMETERS_INFO_ACTION, size: u32, data: *mut c_void) -> io::Result<()> {
    Ok(unsafe { SystemParametersInfoW(action, size, Some(data), SPIF_UPDATEINIFILE) }?)
}

fn mouse() -> io::Result<[i32; 3]> {
    let mut speeds = [0; 3];
    get(SPI_GETMOUSE, 0, speeds.as_mut_ptr().cast())?;
    Ok(speeds)
}

fn sticky() -> io::Result<STICKYKEYS> {
    let mut keys = STICKYKEYS {
        cbSize: size_of::<STICKYKEYS>() as u32,
        ..Default::default()
    };
    get(SPI_GETSTICKYKEYS, keys.cbSize, (&raw mut keys).cast())?;
    Ok(keys)
}

/// Both bits stand in the state where they stand in the mask.
fn shell(on: Option<bool>, bit: SSF_MASK) -> bool {
    let mut state = SHELLSTATEA::default();
    if on == Some(true) {
        state._bitfield1 = bit.0 as i32;
    }
    unsafe { SHGetSetSettings(Some(&mut state), bit, on.is_some()) };
    state._bitfield1 & bit.0 as i32 != 0
}

fn announce(action: SYSTEM_PARAMETERS_INFO_ACTION, area: &str) {
    let text = HSTRING::from(area);
    let area = if area.is_empty() {
        LPARAM(0)
    } else {
        LPARAM(text.as_ptr() as isize)
    };
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(action.0 as usize),
            area,
            SMTO_ABORTIFHUNG,
            200,
            None,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::RegDeleteTreeW;

    #[test]
    fn the_list_is_in_the_order_of_the_numbers() {
        for (n, tweak) in Tweak::ALL.into_iter().enumerate() {
            assert_eq!(tweak as usize, n);
        }
    }

    /// Only below its own temporary key, never in the settings of Windows.
    struct Place(String, std::path::PathBuf);

    impl Place {
        fn new(name: &str) -> Self {
            let name = format!("new_win-test-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(&name);
            Self(format!(r"Software\{name}"), folder)
        }

        fn store(&self) -> Shared<Before> {
            Shared::new(self.1.clone())
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(&self.0)) };
            let _ = std::fs::remove_dir_all(&self.1);
        }
    }

    #[test]
    fn every_switch_goes_both_ways_and_is_right_before_the_first_one() -> io::Result<()> {
        let place = Place::new("tweaks");
        let (root, store) = (place.0.as_str(), place.store());
        for tweak in Tweak::ALL {
            let usual = tweak.numbers().unwrap().usual;
            let none = tweak.values(root)?;
            assert!(none.iter().all(Option::is_none));
            assert_eq!(tweak.says(&none), usual, "{tweak:?}");
            for on in [!usual, usual, !usual, usual] {
                tweak.turn(root, &store, on)?;
                assert_eq!(tweak.says(&tweak.values(root)?), on, "{tweak:?}");
            }
            // Windows had none of these numbers, and now it has none again.
            assert_eq!(tweak.values(root)?, none, "{tweak:?}");
        }
        Ok(())
    }

    #[test]
    fn what_was_chosen_in_windows_comes_back_as_it_was() -> io::Result<()> {
        let place = Place::new("before");
        let root = place.0.as_str();
        let turn = |tweak: Tweak, on| tweak.turn(root, &place.store(), on);
        // Some suggestions are switched off already, one is on, one is not said.
        let mut own = vec![Some(0); TIPS.len()];
        (own[3], own[5]) = (Some(1), None);
        Tips.set(root, &own)?;
        assert!(Tips.says(&Tips.values(root)?));
        turn(Tips, false)?;
        assert_eq!(Tips.values(root)?, vec![Some(0); TIPS.len()]);
        turn(Tips, true)?;
        assert_eq!(Tips.values(root)?, own);
        // To want what is there already changes nothing.
        turn(Tips, true)?;
        assert_eq!(Tips.values(root)?, own);

        // Neither This PC nor the home page: the folder of downloads.
        ThisPc.set(root, &[Some(3)])?;
        turn(ThisPc, true)?;
        assert_eq!(ThisPc.values(root)?, [Some(1)]);
        turn(ThisPc, false)?;
        assert_eq!(ThisPc.values(root)?, [Some(3)]);

        // What was changed in Windows since then is not a reason to go wrong.
        Tips.set(root, &vec![Some(0); TIPS.len()])?;
        ThisPc.set(root, &[Some(1)])?;
        turn(Tips, true)?;
        turn(ThisPc, false)?;
        assert_eq!(
            (Tips.values(root)?, ThisPc.values(root)?),
            (own, vec![Some(3)])
        );
        Ok(())
    }

    // Reading changes nothing, so the real functions can be asked.
    #[test]
    fn windows_answers_about_what_only_its_functions_know() -> io::Result<()> {
        for tweak in [Acceleration, StickyKeys, Animation, Extensions, Hidden] {
            let values = tweak.asked()?;
            assert!(!values.is_empty() && values.iter().all(Option::is_some));
        }
        Ok(())
    }
}
