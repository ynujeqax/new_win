//! Only the production desktop binary includes the system handoff.
//! The shell owns all application prompts. Never force-close a session.
use super::{Action, Request};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows::{
    Win32::{
        Foundation::*,
        Security::*,
        System::{
            Power::*,
            Shutdown::*,
            Threading::{GetCurrentProcess, OpenProcessToken},
        },
        UI::Shell::{REST_NOCLOSE, REST_STARTMENULOGOFF, SHRestricted},
    },
    core::PCWSTR,
};

fn token(rights: TOKEN_ACCESS_MASK) -> Option<(OwnedHandle, LUID)> {
    let mut id = LUID::default();
    let mut handle = HANDLE::default();
    unsafe {
        LookupPrivilegeValueW(PCWSTR::null(), SE_SHUTDOWN_NAME, &mut id).ok()?;
        OpenProcessToken(GetCurrentProcess(), rights, &mut handle).ok()?;
        Some((OwnedHandle::from_raw_handle(handle.0), id))
    }
}

fn can_shutdown() -> bool {
    // TOKEN_PRIVILEGES ends with a variable-length LUID_AND_ATTRIBUTES array.
    // If it does not fit in our bounded read, do not offer these commands.
    #[repr(C)]
    struct Privileges {
        count: u32,
        values: [LUID_AND_ATTRIBUTES; 128],
    }
    let Some((handle, id)) = token(TOKEN_QUERY) else {
        return false;
    };
    let mut buffer = Privileges {
        count: 0,
        values: [LUID_AND_ATTRIBUTES::default(); 128],
    };
    let mut size = 0;
    let read = unsafe {
        GetTokenInformation(
            HANDLE(handle.as_raw_handle()),
            TokenPrivileges,
            Some((&mut buffer as *mut Privileges).cast()),
            size_of::<Privileges>() as u32,
            &mut size,
        )
    };
    read.is_ok()
        && buffer
            .values
            .get(..buffer.count as usize)
            .is_some_and(|items| items.iter().any(|item| item.Luid == id))
}

pub(super) fn available() -> Vec<Action> {
    let mut items = vec![Action::Lock];
    // One removes the command, two forces it to be shown.
    let sign_out = unsafe { SHRestricted(REST_STARTMENULOGOFF) } != 1;
    let sign_out = sign_out.then_some(Action::SignOut);
    if unsafe { SHRestricted(REST_NOCLOSE) } != 0 || !can_shutdown() {
        items.extend(sign_out);
        return items;
    }
    let mut capabilities = SYSTEM_POWER_CAPABILITIES::default();
    if unsafe { GetPwrCapabilities(&mut capabilities) } {
        if capabilities.SystemS1
            || capabilities.SystemS2
            || capabilities.SystemS3
            || capabilities.AoAc
        {
            items.push(Action::Sleep);
        }
        if capabilities.SystemS4
            && capabilities.HiberFilePresent
            && u32::from(capabilities.HiberFileType)
                == windows::Win32::System::SystemServices::HIBERFILE_TYPE_FULL
        {
            items.push(Action::Hibernate);
        }
    }
    items.extend(sign_out);
    items.extend([Action::ShutDown, Action::Restart]);
    items
}

pub(super) fn send(Request(action): Request) -> bool {
    if !available().contains(&action) {
        return false;
    }
    if action == Action::Lock {
        return unsafe { LockWorkStation().is_ok() };
    }
    if action == Action::SignOut {
        // Without force: a program with unsaved work can still stop it.
        return unsafe { ExitWindowsEx(EWX_LOGOFF, SHTDN_REASON_FLAG_PLANNED).is_ok() };
    }
    let Some((handle, id)) = token(TOKEN_QUERY | TOKEN_ADJUST_PRIVILEGES) else {
        return false;
    };
    let token = HANDLE(handle.as_raw_handle());
    let next = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        Privileges: [LUID_AND_ATTRIBUTES {
            Luid: id,
            Attributes: SE_PRIVILEGE_ENABLED,
        }],
    };
    let mut previous = TOKEN_PRIVILEGES::default();
    let mut length = 0;
    unsafe {
        // Only a right already assigned to this account can be enabled.
        let changed = AdjustTokenPrivileges(
            token,
            false,
            Some(&next),
            size_of::<TOKEN_PRIVILEGES>() as u32,
            Some(&mut previous),
            Some(&mut length),
        );
        if changed.is_err() || GetLastError() != ERROR_SUCCESS {
            return false;
        }
        let sent = match action {
            Action::Lock | Action::SignOut => false,
            Action::Sleep | Action::Hibernate => {
                SetSuspendState(action == Action::Hibernate, false, false)
            }
            Action::Restart | Action::ShutDown => {
                let mode = if action == Action::Restart {
                    EWX_REBOOT
                } else {
                    EWX_POWEROFF
                };
                ExitWindowsEx(mode, SHTDN_REASON_FLAG_PLANNED).is_ok()
            }
        };
        if previous.PrivilegeCount > 0 {
            let _ = AdjustTokenPrivileges(token, false, Some(&previous), 0, None, None);
        }
        sent
    }
}
