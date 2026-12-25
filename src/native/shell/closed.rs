//! The taskbar button of a program that may never have run. Its windows are
//! known by the program file or, for most Store apps, by the ID of the app.
use super::{
    running::{entry, own_file},
    *,
};
use crate::native::tasks::{AppKey, pins::Pin};
use std::path::Path;
use windows::{
    Win32::{
        Storage::Packaging::Appx::*,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, STGM_READ},
    },
    core::{HSTRING, w},
};

/// None when the entry only starts a part of another program, or a file whose
/// windows cannot be known before.
pub fn pin_entry(app: &App) -> Option<Pin> {
    let _sta = Apartment::enter().ok()?;
    let item: IShellItem = unsafe { SHCreateItemFromParsingName(&entry(&app.id), None) }.ok()?;
    let file = match own_file(&item) {
        None if app.id.contains('!') => packaged(&app.id)?,
        file => Some(file?),
    };
    let key = match file {
        Some(file) => AppKey::Image(real(&file)?),
        None => AppKey::App(app.id.clone()),
    };
    let pin = Pin {
        app: key,
        id: app.id.clone(),
        name: app.name.clone(),
    };
    pin.valid().then_some(pin)
}

/// The same letters as in the path that Windows gives for a running program.
fn real(file: &Path) -> Option<PathBuf> {
    let path = file.canonicalize().ok()?.into_os_string().into_string();
    let path = path.ok()?;
    Some(path.strip_prefix(r"\\?\").unwrap_or(&path).into())
}

/// The file of a desktop program in a package. Other apps show their windows
/// through a host, so they are Some(None).
fn packaged(id: &str) -> Option<Option<PathBuf>> {
    let folder = package_folder(id.split_once('!')?.0)?;
    unsafe {
        let manifest = HSTRING::from(folder.join("AppxManifest.xml").as_path());
        let factory: IAppxFactory =
            CoCreateInstance(&AppxFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = SHCreateStreamOnFileEx(&manifest, STGM_READ.0, 0, false, None).ok()?;
        let apps = factory.CreateManifestReader(&stream).ok()?;
        let apps = apps.GetApplications().ok()?;
        while apps.GetHasCurrent().ok()?.as_bool() {
            let app = apps.GetCurrent().ok()?;
            if take_string(app.GetAppUserModelId().ok()?).ok()? == *id {
                let value = |name| take_string(app.GetStringValue(name).ok()?).ok();
                let file = value(w!("Executable")).filter(|file| !file.is_empty());
                // Newer manifests may leave the entry of a desktop program out.
                let desktop = value(w!("EntryPoint"))
                    .is_none_or(|v| v.is_empty() || v == "Windows.FullTrustApplication");
                return Some(file.filter(|_| desktop).map(|file| folder.join(file)));
            }
            let _ = apps.MoveNext().ok()?;
        }
    }
    None
}

pub(super) fn package_folder(family: &str) -> Option<PathBuf> {
    let family = HSTRING::from(family);
    let (mut count, mut length) = (0, 0);
    unsafe {
        let _ = GetPackagesByPackageFamily(&family, &mut count, None, &mut length, None);
        let mut names = vec![PWSTR::null(); count as usize];
        let mut text = vec![0u16; length as usize];
        GetPackagesByPackageFamily(
            &family,
            &mut count,
            Some(names.as_mut_ptr()),
            &mut length,
            Some(PWSTR(text.as_mut_ptr())),
        )
        .ok()
        .ok()?;
        let name = PCWSTR(names.first()?.0);
        let mut path = [0u16; 1024];
        let mut length = path.len() as u32;
        GetPackagePathByFullName(name, &mut length, Some(PWSTR(path.as_mut_ptr())))
            .ok()
            .ok()?;
        let end = (length as usize).checked_sub(1)?;
        Some(PathBuf::from(OsString::from_wide(path.get(..end)?)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only reads. Names of programs are private, so it prints numbers.
    #[test]
    #[ignore = "reads the installed programs"]
    fn live_closed_programs_can_be_pinned() -> Result<()> {
        let (mut files, mut desktop, mut hosted, mut refused) = (0, 0, 0, 0);
        let start = std::time::Instant::now();
        let apps = scan()?.apps;
        println!("list in {:?}", start.elapsed());
        let start = std::time::Instant::now();
        for app in &apps {
            match pin_entry(app).map(|pin| pin.app) {
                Some(AppKey::Image(path)) => {
                    assert!(path.is_file());
                    match app.id.contains('!') {
                        true => desktop += 1,
                        false => files += 1,
                    }
                }
                Some(_) => hosted += 1,
                None => refused += 1,
            }
        }
        println!("{files} files, {desktop} desktop programs in packages, {hosted} Store apps");
        println!(
            "{refused} refused, {:?} for {}",
            start.elapsed(),
            apps.len()
        );

        // An open program has the same button before and after its start.
        let (mut same, mut different) = (0, 0);
        for task in crate::native::tasks::snapshot()? {
            let window = task.target.window().expect("still open");
            let open = pin(window, task.app.clone()).filter(|pin| !pin.id.is_empty());
            let Some(open) = open else { continue };
            let app = App {
                id: open.id,
                name: open.name,
            };
            match pin_entry(&app).is_some_and(|pin| pin.app == task.app) {
                true => same += 1,
                false => different += 1,
            }
        }
        println!("open programs: {same} the same, {different} different");
        assert_eq!(different, 0);
        Ok(())
    }
}
