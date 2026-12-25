//! The files a confirmed process has loaded. Nothing is loaded here to look.
use super::{process_control as control, version};
use std::{ffi::OsString, io, os::windows::ffi::OsStringExt, path::PathBuf};
use windows::Win32::{
    Foundation::HMODULE,
    System::{
        ProcessStatus::{EnumProcessModulesEx, GetModuleFileNameExW, LIST_MODULES_ALL},
        Threading::{PROCESS_QUERY_INFORMATION, PROCESS_VM_READ},
    },
};

#[derive(Clone, Debug)]
pub struct Module {
    pub path: PathBuf,
    pub version: Option<String>,
}

/// In the order of loading, the program itself first. Reads every file for its
/// version, so call it from a worker.
pub fn list(pid: u32, started: u64) -> io::Result<Vec<Module>> {
    // One handle for the whole list, so the number cannot get another owner.
    let process = control::open(pid, started, PROCESS_QUERY_INFORMATION | PROCESS_VM_READ)?;
    let mut found: Vec<HMODULE> = vec![HMODULE::default(); 512];
    loop {
        let size = size_of_val(&found[..]) as u32;
        let mut needed = 0;
        let start = found.as_mut_ptr();
        unsafe { EnumProcessModulesEx(process.0, start, size, &mut needed, LIST_MODULES_ALL)? };
        let count = needed as usize / size_of::<HMODULE>();
        if count <= found.len() {
            found.truncate(count);
            break;
        }
        // More can be loaded between the two calls.
        found.resize(count + 64, HMODULE::default());
    }
    let mut name = vec![0; 32768];
    let mut modules: Vec<Module> = Vec::new();
    for module in found {
        let n = unsafe { GetModuleFileNameExW(Some(process.0), Some(module), &mut name) };
        // It was unloaded meanwhile.
        if n == 0 {
            continue;
        }
        let path = PathBuf::from(OsString::from_wide(&name[..n as usize]));
        if !modules.iter().any(|m| m.path == path) {
            let version = version::number(&path);
            modules.push(Module { path, version });
        }
    }
    Ok(modules)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::processes;

    #[test]
    fn this_test_has_loaded_itself_and_windows() {
        let pid = std::process::id();
        let started = processes::identity(pid).unwrap().0;
        let found = list(pid, started).unwrap();
        assert_eq!(found[0].path, std::env::current_exe().unwrap());
        let system = found
            .iter()
            .find(|m| m.path.ends_with("ntdll.dll"))
            .unwrap();
        assert!(system.version.is_some());
        assert!(list(pid, started + 1).is_err());
    }
}
