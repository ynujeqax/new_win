//! The three modes without a documented interface. See `quick`.
use super::Quiet;
use crate::native::{
    machine,
    shell::{Apartment, take_string},
};
use std::time::{SystemTime, UNIX_EPOCH};
use windows::{
    Win32::{
        Foundation::{E_FAIL, E_NOTIMPL, ERROR_FILE_NOT_FOUND},
        System::{
            Com::{CLSCTX_ALL, CoCreateInstance},
            Registry::*,
        },
    },
    core::{BOOL, GUID, HRESULT, HSTRING, IUnknown, IUnknown_Vtbl, PCWSTR, PWSTR, Result},
};

/// Another build may be added only after a check on it.
const BUILD: u32 = 26_100;

fn checked() -> Result<()> {
    match machine::build() {
        Some(BUILD) => Ok(()),
        _ => Err(E_NOTIMPL.into()),
    }
}

#[allow(non_snake_case, dead_code)]
mod raw {
    use super::*;
    use std::ffi::c_void;

    // Methods after the last one used here are left out.
    #[windows::core::interface("6BFF4732-81EC-4FFB-AE67-B6C1BC29631F")]
    pub unsafe trait QuietHours: IUnknown {
        pub fn UserSelectedProfile(&self, id: *mut PWSTR) -> HRESULT;
        pub fn SetUserSelectedProfile(&self, id: PCWSTR) -> HRESULT;
        pub fn GetProfile(&self, id: PCWSTR, profile: *mut *mut c_void) -> HRESULT;
        pub fn GetAllProfileData(&self, count: *mut u32, data: *mut *mut c_void) -> HRESULT;
        pub fn GetDisplayNameForProfile(&self, id: PCWSTR, name: *mut PWSTR) -> HRESULT;
        pub fn QuietMomentsManager(&self, manager: *mut *mut c_void) -> HRESULT;
        pub fn OffProfileId(&self, id: *mut PWSTR) -> HRESULT;
        pub fn ActiveQuietMomentProfile(&self, id: *mut PWSTR) -> HRESULT;
        pub fn SetActiveQuietMomentProfile(&self, id: PCWSTR) -> HRESULT;
        pub fn ActiveProfile(&self, id: *mut PWSTR) -> HRESULT;
    }

    #[windows::core::interface("DB3AFBFB-08E6-46C6-AA70-BF9A34C30AB7")]
    pub unsafe trait RadioManager: IUnknown {
        pub fn IsRMSupported(&self, supported: *mut u32) -> HRESULT;
        pub fn GetUIRadioInstances(&self, instances: *mut *mut c_void) -> HRESULT;
        pub fn GetSystemRadioState(
            &self,
            enabled: *mut BOOL,
            unknown: *mut i32,
            reason: *mut i32,
        ) -> HRESULT;
        pub fn SetSystemRadioState(&self, enabled: BOOL) -> HRESULT;
    }
}

const QUIET_HOURS: GUID = GUID::from_u128(0xF53321FA_34F8_4B7F_B9A3_361877CB94CF);
const RADIOS: GUID = GUID::from_u128(0x581333F6_28DB_41BE_BC7A_FF201F12F3F6);
/// What the switch in Settings selects.
const PRIORITY: &str = "Microsoft.QuietHoursProfile.PriorityOnly";
const UNRESTRICTED: &str = "Microsoft.QuietHoursProfile.Unrestricted";

fn string(call: impl FnOnce(*mut PWSTR) -> HRESULT) -> Result<String> {
    let mut text = PWSTR::null();
    call(&mut text).ok()?;
    let text = unsafe { take_string(text)? };
    Ok(text.to_string_lossy().into_owned())
}

/// `act` receives the interface only after it names the expected profile.
fn quiet_hours<T>(act: impl FnOnce(&raw::QuietHours) -> Result<T>) -> Result<T> {
    checked()?;
    let _sta = Apartment::enter()?;
    let hours: raw::QuietHours = unsafe { CoCreateInstance(&QUIET_HOURS, None, CLSCTX_ALL)? };
    if string(|id| unsafe { hours.OffProfileId(id) })? != UNRESTRICTED {
        return Err(E_FAIL.into());
    }
    act(&hours)
}

pub fn quiet() -> Result<Quiet> {
    quiet_hours(|hours| unsafe {
        let chosen = string(|id| hours.UserSelectedProfile(id))?;
        let active = string(|id| hours.ActiveProfile(id))?;
        Ok(if chosen != UNRESTRICTED {
            Quiet::On
        } else if active != UNRESTRICTED && !active.is_empty() {
            Quiet::Rule
        } else {
            Quiet::Off
        })
    })
}

pub fn set_quiet(on: bool) -> Result<()> {
    let profile = HSTRING::from(if on { PRIORITY } else { UNRESTRICTED });
    quiet_hours(|hours| unsafe { hours.SetUserSelectedProfile(PCWSTR(profile.as_ptr())).ok() })
}

fn radio_manager() -> Result<raw::RadioManager> {
    unsafe { CoCreateInstance(&RADIOS, None, CLSCTX_ALL) }
}

/// Windows answers whether radios may work, the opposite of airplane mode.
/// Its own record of the mode must agree.
pub fn airplane() -> Result<bool> {
    checked()?;
    let _sta = Apartment::enter()?;
    let (mut enabled, mut unknown, mut reason) = (BOOL(0), 0, 0);
    let manager = radio_manager()?;
    unsafe { manager.GetSystemRadioState(&mut enabled, &mut unknown, &mut reason) }.ok()?;
    let mut record = 0u32;
    let mut size = 4;
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(r"SYSTEM\CurrentControlSet\Control\RadioManagement\SystemRadioState"),
            PCWSTR::null(),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut record).cast()),
            Some(&mut size),
        )
    }
    .ok()?;
    if enabled.as_bool() == (record == 0) {
        Ok(!enabled.as_bool())
    } else {
        Err(E_FAIL.into())
    }
}

pub fn set_airplane(on: bool) -> Result<()> {
    airplane()?;
    if cfg!(any(test, feature = "test-profile")) {
        return Err(E_NOTIMPL.into());
    }
    let _sta = Apartment::enter()?;
    unsafe { radio_manager()?.SetSystemRadioState((!on).into()).ok() }
}

/// Settings keeps night light in the user's own registry and watches it.
const NIGHT: &str = r"Software\Microsoft\Windows\CurrentVersion\CloudStore\Store\DefaultAccount\Current\default$windows.data.bluelightreduction.bluelightreductionstate\windows.data.bluelightreduction.bluelightreductionstate";
const HEAD: [u8; 9] = [0x43, 0x42, 1, 0, 0x0a, 2, 1, 0, 0x2a];
/// The start of the inner record.
const INNER: [u8; 4] = [0x43, 0x42, 1, 0];

fn variable(mut n: u64, out: &mut Vec<u8>) {
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

/// The whole record. The field "10 00" is present only while the light is on.
fn night_record(on: bool, now: SystemTime) -> Vec<u8> {
    let since = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    let mut inner = INNER.to_vec();
    if on {
        inner.extend([0x10, 0]);
    }
    inner.extend([0xd0, 0x0a, 2, 0xc6, 0x14]);
    let ticks = since.as_nanos() as u64 / 100 + 116_444_736_000_000_000;
    variable(ticks, &mut inner);
    inner.push(0);
    let mut data = HEAD.to_vec();
    data.push(6);
    variable(since.as_secs(), &mut data);
    data.extend([0x2a, 0x2b, 0x0e, inner.len() as u8]);
    data.extend(inner);
    data.extend([0; 3]);
    data
}

/// `None` for a record of another shape.
fn night_in(data: &[u8]) -> Option<bool> {
    let rest = data.strip_prefix(&HEAD)?;
    // The record before the first use, and after a reset.
    if rest == [0x2a, 0, 0, 0] {
        return Some(false);
    }
    let rest = rest.strip_prefix(&[6])?;
    let time = rest.iter().position(|b| b & 0x80 == 0)?;
    let rest = rest[time + 1..].strip_prefix(&[0x2a, 0x2b, 0x0e])?;
    let (&len, rest) = rest.split_first()?;
    let inner = rest.get(..usize::from(len))?.strip_prefix(&INNER)?;
    match inner {
        [0x10, 0, 0xd0, ..] => Some(true),
        [0xd0, ..] => Some(false),
        _ => None,
    }
}

pub fn night() -> Result<bool> {
    checked()?;
    let mut data = [0u8; 256];
    let mut size = data.len() as u32;
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(NIGHT),
            windows::core::w!("Data"),
            RRF_RT_REG_BINARY,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if code == ERROR_FILE_NOT_FOUND {
        return Ok(false);
    }
    code.ok()?;
    night_in(&data[..size as usize]).ok_or_else(|| E_FAIL.into())
}

pub fn set_night(on: bool) -> Result<()> {
    // Never replace a record that cannot be read.
    night()?;
    let data = night_record(on, SystemTime::now());
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(NIGHT),
            windows::core::w!("Data"),
            REG_BINARY.0,
            Some(data.as_ptr().cast()),
            data.len() as u32,
        )
    }
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn night_light_records_have_the_shape_windows_writes() {
        let now = UNIX_EPOCH + Duration::from_secs(1_797_683_895);
        let (on, off) = (night_record(true, now), night_record(false, now));
        // The lengths known from Windows 10 and 11.
        assert_eq!((on.len(), off.len()), (43, 41));
        assert_eq!((on[18], off[18]), (0x15, 0x13));
        assert_eq!(on[23..25], [0x10, 0]);
        // The same moment as Windows wrote it on this computer.
        assert_eq!(on[10..15], [0xb7, 0xf5, 0x99, 0xd9, 0x06]);
        assert_eq!(night_in(&on), Some(true));
        assert_eq!(night_in(&off), Some(false));
        let fresh = [&HEAD[..], &[0x2a, 0, 0, 0]].concat();
        assert_eq!(night_in(&fresh), Some(false));
        for cut in 0..on.len() - 3 {
            assert_eq!(night_in(&on[..cut]), None, "{cut}");
        }
        assert_eq!(night_in(&[0x43; 43]), None);
    }
}
