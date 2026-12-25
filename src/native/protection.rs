//! Whether this computer is protected. Everything here is readable by every
//! user, and nothing is changed.
use super::{
    machine::number,
    updates::{self, Updates},
};
use windows::{
    Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemCodeIntegrityInformation},
    Win32::System::{SecurityCenter::*, TpmBaseServices::Tbsi_GetDeviceInfo},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Good,
    /// Windows does not watch it, so it cannot tell.
    Unwatched,
    Poor,
    /// It is off for a while.
    Snoozed,
}

/// What happens when a program asks for the rights of an administrator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accounts {
    Asks,
    /// The rights are given without a question.
    Silent,
    Off,
}

/// None is what Windows did not tell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Protection {
    pub antivirus: Option<Health>,
    pub firewall: Option<Health>,
    pub accounts: Option<Accounts>,
    pub secure_boot: Option<bool>,
    /// The version of the security chip, 0 without one.
    pub chip: Option<u8>,
    /// Only checked code runs in the kernel, in this session of Windows.
    pub memory: Option<bool>,
    pub updates: Updates,
}

const POLICIES: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System";
const SECURE_BOOT: &str = r"SYSTEM\CurrentControlSet\Control\SecureBoot\State";

fn health(part: WSC_SECURITY_PROVIDER) -> Option<Health> {
    let mut found = WSC_SECURITY_PROVIDER_HEALTH::default();
    unsafe { WscGetSecurityProviderHealth(part.0 as u32, &mut found) }.ok()?;
    match found {
        WSC_SECURITY_PROVIDER_HEALTH_GOOD => Some(Health::Good),
        WSC_SECURITY_PROVIDER_HEALTH_NOTMONITORED => Some(Health::Unwatched),
        WSC_SECURITY_PROVIDER_HEALTH_POOR => Some(Health::Poor),
        WSC_SECURITY_PROVIDER_HEALTH_SNOOZE => Some(Health::Snoozed),
        _ => None,
    }
}

fn accounts(on: Option<u32>, prompt: Option<u32>) -> Option<Accounts> {
    Some(match (on?, prompt) {
        (0, _) => Accounts::Off,
        (_, Some(0)) => Accounts::Silent,
        _ => Accounts::Asks,
    })
}

fn chip() -> Option<u8> {
    // The version of the structure, that of the chip, its interface and its kind.
    let mut info = [0u32; 4];
    const MISSING: u32 = 0x8028_400f;
    match unsafe { Tbsi_GetDeviceInfo(size_of_val(&info) as u32, info.as_mut_ptr().cast()) } {
        // 1 stands for the version 1.2.
        0 => u8::try_from(info[1]).ok().filter(|v| *v > 0),
        MISSING => Some(0),
        _ => None,
    }
}

fn memory() -> Option<bool> {
    const CHECKED: u32 = 0x400;
    let mut info = [8u32, 0];
    let size = size_of_val(&info) as u32;
    let to = info.as_mut_ptr().cast();
    let kind = SystemCodeIntegrityInformation;
    unsafe { NtQuerySystemInformation(kind, to, size, std::ptr::null_mut()) }
        .is_ok()
        .then_some(info[1] & CHECKED != 0)
}

pub fn read() -> Protection {
    Protection {
        antivirus: health(WSC_SECURITY_PROVIDER_ANTIVIRUS),
        firewall: health(WSC_SECURITY_PROVIDER_FIREWALL),
        accounts: accounts(
            number(POLICIES, "EnableLUA"),
            number(POLICIES, "ConsentPromptBehaviorAdmin"),
        ),
        secure_boot: number(SECURE_BOOT, "UEFISecureBootEnabled").map(|n| n != 0),
        chip: chip(),
        memory: memory(),
        updates: updates::read(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rights_without_a_question_are_not_called_protected() {
        assert_eq!(accounts(None, Some(5)), None);
        assert_eq!(accounts(Some(0), Some(5)), Some(Accounts::Off));
        assert_eq!(accounts(Some(1), Some(0)), Some(Accounts::Silent));
        assert_eq!(accounts(Some(1), Some(5)), Some(Accounts::Asks));
        assert_eq!(accounts(Some(1), None), Some(Accounts::Asks));
    }

    #[test]
    fn this_computer_tells_about_its_protection() {
        let found = read();
        assert!(found.accounts.is_some() && found.memory.is_some());
    }
}
