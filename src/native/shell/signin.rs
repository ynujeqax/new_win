//! Apps from packages that start at sign-in. Windows keeps the state of each
//! beside the data of its package, and the manifest says what is started.
use super::{closed::package_folder, running::entry, *};
use crate::native::startup::{self, Entry, Source};
use windows::{
    Win32::{
        Data::Xml::XmlLite::*,
        Foundation::S_OK,
        System::{
            Com::{IStream, STGM_READ},
            Registry::{HKEY_CURRENT_USER, REG_DWORD},
        },
    },
    core::{HSTRING, Interface},
};

const PACKAGES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";

/// What a package may start at sign-in.
#[derive(Debug, PartialEq)]
struct Task {
    id: String,
    /// The app of the package that has the name and the icon.
    app: String,
    file: String,
    arguments: String,
}

/// Only reads. An app whose manifest or name Windows does not give is left out.
pub(in crate::native) fn entries() -> std::io::Result<Vec<Entry>> {
    let Some(packages) = startup::open(HKEY_CURRENT_USER, PACKAGES)? else {
        return Ok(Vec::new());
    };
    let _sta = Apartment::enter()?;
    let mut all = Vec::new();
    for family in startup::keys(&packages) {
        let states = states(&format!(r"{PACKAGES}\{family}"));
        if !states.is_empty() {
            all.extend(package(&family, &states).unwrap_or_default());
        }
    }
    Ok(all)
}

/// The names below a package that have a state. Not all of them are tasks.
fn states(package: &str) -> Vec<(String, u32)> {
    let open = |path: &str| startup::open(HKEY_CURRENT_USER, path).ok().flatten();
    let state = |name: String| {
        let values = startup::values(&open(&format!(r"{package}\{name}"))?).ok()?;
        let state = values.iter().find(|v| v.0 == "State" && v.1 == REG_DWORD)?;
        Some((name, u32::from_le_bytes(state.2[..].try_into().ok()?)))
    };
    let names = open(package).map(|key| startup::keys(&key));
    names.into_iter().flatten().filter_map(state).collect()
}

/// `StartupTaskState` of Windows: switched on by the user or by a policy.
fn enabled(state: u32) -> bool {
    matches!(state, 2 | 4)
}

fn package(family: &str, states: &[(String, u32)]) -> Option<Vec<Entry>> {
    let folder = package_folder(family)?;
    let manifest = HSTRING::from(folder.join("AppxManifest.xml").as_path());
    let manifest =
        unsafe { SHCreateStreamOnFileEx(&manifest, STGM_READ.0, 0, false, None) }.ok()?;
    let entry = |task: Task| {
        let (name, state) = states.iter().find(|s| s.0 == task.id)?;
        let id = entry(&format!("{family}!{}", task.app));
        let item: IShellItem = unsafe { SHCreateItemFromParsingName(&id, None) }.ok()?;
        let program = folder.join(task.file.replace('/', r"\"));
        let command = format!("\"{}\" {}", program.display(), task.arguments);
        Some(Entry {
            source: Source::Store,
            name: format!(r"{family}\{name}"),
            title: Some(label(&item, SIGDN_NORMALDISPLAY).ok()?),
            command: command.trim_end().into(),
            program: Some(program).filter(|p| p.is_file()),
            enabled: enabled(*state),
            more: false,
        })
    };
    Some(
        tasks(&manifest)
            .ok()?
            .into_iter()
            .filter_map(entry)
            .collect(),
    )
}

fn tasks(manifest: &IStream) -> Result<Vec<Task>> {
    let mut reader: Option<IXmlReader> = None;
    unsafe { CreateXmlReader(&IXmlReader::IID, &raw mut reader as *mut _, None)? };
    let reader = reader.ok_or_else(|| Error::from_hresult(E_FAIL))?;
    unsafe { reader.SetInput(manifest)? };

    let mut all = Vec::new();
    let (mut app, mut own) = (String::new(), String::new());
    let (mut file, mut arguments) = (String::new(), String::new());
    let mut kind = XmlNodeType::default();
    loop {
        let read = unsafe { reader.Read(Some(&mut kind)) };
        if read != S_OK {
            // The end is another kind of success.
            return read.ok().map(|()| all);
        }
        if kind != XmlNodeType_Element {
            continue;
        }
        let element = text(|text| unsafe { reader.GetLocalName(text, None) })?;
        match &*element {
            "Application" => {
                app = attribute(&reader, "Id")?;
                own = attribute(&reader, "Executable")?;
            }
            "Extension" => {
                file = attribute(&reader, "Executable")?;
                arguments = attribute(&reader, "Parameters")?;
            }
            "StartupTask" => all.push(Task {
                id: attribute(&reader, "TaskId")?,
                app: app.clone(),
                // An extension without a file starts the app itself.
                file: if file.is_empty() { &own } else { &file }.clone(),
                arguments: arguments.clone(),
            }),
            _ => {}
        }
    }
}

/// Of the element where the reader stands, in any of the many namespaces that a
/// manifest has. Empty without it.
fn attribute(reader: &IXmlReader, name: &str) -> Result<String> {
    unsafe {
        let mut next = reader.MoveToFirstAttribute();
        while next == S_OK {
            if text(|text| reader.GetLocalName(text, None))? == name {
                return text(|text| reader.GetValue(text, None));
            }
            next = reader.MoveToNextAttribute();
        }
        next.ok()?;
    }
    Ok(String::new())
}

/// The reader keeps the text only until its next step.
fn text(read: impl FnOnce(*mut PCWSTR) -> Result<()>) -> Result<String> {
    let mut text = PCWSTR::null();
    read(&mut text)?;
    Ok(unsafe { text.to_string()? })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(manifest: &str) -> Result<Vec<Task>> {
        tasks(&unsafe { SHCreateMemStream(Some(manifest.as_bytes())) }.unwrap())
    }

    #[test]
    fn a_manifest_names_the_file_of_every_task() -> Result<()> {
        let task = |id: &str, app: &str, file: &str, arguments: &str| Task {
            id: id.into(),
            app: app.into(),
            file: file.into(),
            arguments: arguments.into(),
        };
        let manifest = r#"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="a" xmlns:desktop="b" xmlns:uap5="c" xmlns:uap10="d"><Applications>
<Application Id="App" Executable="app\Own.exe"><Extensions>
<desktop:Extension Category="windows.startupTask" Executable="app/Start.exe" uap10:Parameters="--startup">
<desktop:StartupTask TaskId="First" Enabled="false" DisplayName="Demo"/></desktop:Extension>
<uap5:Extension Category="windows.startupTask"><uap5:StartupTask TaskId="Друга"/></uap5:Extension>
</Extensions></Application>
<Application Id="Other" Executable="Other.exe"/></Applications></Package>"#;
        let first = task("First", "App", "app/Start.exe", "--startup");
        let second = task("Друга", "App", r"app\Own.exe", "");
        assert_eq!(parse(manifest)?, [first, second]);
        // A damaged manifest is an error, not a shorter list.
        assert!(parse(&manifest[..manifest.len() - 20]).is_err());
        Ok(())
    }

    #[test]
    fn only_the_user_or_a_policy_switches_a_task_on() {
        assert_eq!(
            [0, 1, 2, 3, 4, 5].map(enabled),
            [false, false, true, false, true, false]
        );
    }

    /// Only reads. Names of programs are private, so it prints numbers.
    #[test]
    #[ignore = "reads the installed programs"]
    fn live_apps_of_packages_have_a_name_and_a_file() -> std::io::Result<()> {
        let start = std::time::Instant::now();
        let all = entries()?;
        println!("{} apps in {:?}", all.len(), start.elapsed());
        for entry in all {
            assert!(entry.source == Source::Store && !entry.title.unwrap().is_empty());
            assert!(entry.program.is_some());
        }
        Ok(())
    }
}
