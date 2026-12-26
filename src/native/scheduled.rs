//! Programs that the Task Scheduler starts at sign-in. The tasks of Windows
//! itself are parts of it and are left out, as its own services are.
use super::{
    details,
    shell::Apartment,
    startup::{Entry, Source},
};
use std::io;
use windows::{
    Win32::{
        Foundation::{HLOCAL, LocalFree},
        Security::Authorization::ConvertStringSidToSidW,
        Security::PSID,
        System::{
            Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
            TaskScheduler::*,
            Variant::VARIANT,
        },
    },
    core::{BSTR, HSTRING, Interface, Result},
};

const WINDOWS: &str = r"\Microsoft\Windows";

/// Tells the tasks of this person from those of others.
struct Person {
    domain: String,
    name: String,
}

fn connect() -> Result<ITaskService> {
    let none = VARIANT::default();
    unsafe {
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        service.Connect(&none, &none, &none, &none)?;
        Ok(service)
    }
}

/// Only reads. A task that Windows does not show to this person is left out.
pub(super) fn entries() -> io::Result<Vec<Entry>> {
    let _sta = Apartment::enter()?;
    let service = connect()?;
    let person = unsafe {
        Person {
            domain: service.ConnectedDomain()?.to_string(),
            name: service.ConnectedUser()?.to_string(),
        }
    };
    let mut all = Vec::new();
    let mut folders = vec![unsafe { service.GetFolder(&BSTR::from(r"\"))? }];
    while let Some(folder) = folders.pop() {
        let tasks = unsafe { folder.GetTasks(TASK_ENUM_HIDDEN.0) };
        let count = tasks
            .as_ref()
            .map_or(0, |all| unsafe { all.Count() }.unwrap_or(0));
        for n in 1..=count {
            let task = tasks
                .as_ref()
                .ok()
                .and_then(|all| unsafe { all.get_Item(&n.into()) }.ok());
            all.extend(task.and_then(|task| entry(&task, &person).ok().flatten()));
        }
        let Ok(inside) = (unsafe { folder.GetFolders(0) }) else {
            continue;
        };
        for n in 1..=unsafe { inside.Count() }.unwrap_or(0) {
            let next = unsafe { inside.get_Item(&n.into()) };
            let own = |f: &ITaskFolder| unsafe { f.Path() }.is_ok_and(|path| path == WINDOWS);
            folders.extend(next.ok().filter(|folder| !own(folder)));
        }
    }
    Ok(all)
}

fn entry(task: &IRegisteredTask, person: &Person) -> Result<Option<Entry>> {
    let Some((everyone, more, command)) = started(&unsafe { task.Definition()? }, person)? else {
        return Ok(None);
    };
    Ok(Some(Entry {
        source: if everyone {
            Source::MachineTask
        } else {
            Source::UserTask
        },
        name: unsafe { task.Path()? }.to_string(),
        title: None,
        program: super::run::program(&command),
        command,
        enabled: unsafe { task.Enabled()? }.as_bool(),
        more,
    }))
}

/// What a task starts at the sign-in of this person, and whether it does so for
/// everybody and also at other times. None for all other tasks.
fn started(task: &ITaskDefinition, person: &Person) -> Result<Option<(bool, bool, String)>> {
    let (mut everyone, mut more) = (None, false);
    unsafe {
        let triggers = task.Triggers()?;
        let mut count = 0;
        triggers.Count(&mut count)?;
        for n in 1..=count {
            let trigger = triggers.get_Item(n)?;
            let (mut kind, mut on) = Default::default();
            trigger.Type(&mut kind)?;
            trigger.Enabled(&mut on)?;
            if kind != TASK_TRIGGER_LOGON || !on.as_bool() {
                more |= on.as_bool();
                continue;
            }
            let mut user = BSTR::new();
            trigger.cast::<ILogonTrigger>()?.UserId(&mut user)?;
            if user.is_empty() {
                everyone = Some(true);
            } else if person.is(&user.to_string()) {
                everyone = everyone.or(Some(false));
            }
        }
        let Some(everyone) = everyone else {
            return Ok(None);
        };
        let actions = task.Actions()?;
        actions.Count(&mut count)?;
        for n in 1..=count {
            // The others open a part of a program that has no file here.
            let Ok(action) = actions.get_Item(n)?.cast::<IExecAction>() else {
                continue;
            };
            let (mut path, mut arguments) = (BSTR::new(), BSTR::new());
            action.Path(&mut path)?;
            action.Arguments(&mut arguments)?;
            let path = path.to_string();
            let file = path.trim().trim_matches('"');
            let command = format!("\"{file}\" {arguments}");
            return Ok(Some((everyone, more, command.trim_end().into())));
        }
    }
    Ok(None)
}

impl Person {
    /// A task names somebody as "computer\name", by the name alone or by the
    /// number of the account.
    fn is(&self, user: &str) -> bool {
        let named = user.starts_with("S-1-").then(|| account(user)).flatten();
        let user = named.as_deref().unwrap_or(user);
        let (domain, name) = user.rsplit_once('\\').unwrap_or(("", user));
        let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
        same(name, &self.name) && (matches!(domain, "" | ".") || same(domain, &self.domain))
    }
}

fn account(number: &str) -> Option<String> {
    let mut sid = PSID::default();
    unsafe {
        ConvertStringSidToSidW(&HSTRING::from(number), &mut sid).ok()?;
        let name = details::account(sid);
        let _ = LocalFree(Some(HLOCAL(sid.0)));
        name
    }
}

pub(super) fn set_enabled(path: &str, on: bool) -> io::Result<()> {
    let _sta = Apartment::enter()?;
    unsafe {
        let root = connect()?.GetFolder(&BSTR::from(r"\"))?;
        root.GetTask(&BSTR::from(path))?.SetEnabled(on.into())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The definitions exist only in this process, nothing is registered.
    #[test]
    fn only_what_starts_at_this_sign_in_is_an_entry() -> io::Result<()> {
        let _sta = Apartment::enter()?;
        let service = connect()?;
        let person = Person {
            domain: "PC".into(),
            name: "Іра".into(),
        };
        let read = |triggers: &str, actions: &str| {
            let xml = format!(
                "<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\
                 <Triggers>{triggers}</Triggers><Actions>{actions}</Actions></Task>"
            );
            unsafe {
                let task = service.NewTask(0).unwrap();
                task.SetXmlText(&BSTR::from(xml)).unwrap();
                started(&task, &person).unwrap()
            }
        };
        let trigger = |more: &str| format!("<LogonTrigger>{more}</LogonTrigger>");
        let user = |name: &str| trigger(&format!("<UserId>{name}</UserId>"));
        let run = "<Exec><Command>%ProgramFiles%\\A b\\c.exe</Command><Arguments>/tray</Arguments></Exec>";
        let command = r#""%ProgramFiles%\A b\c.exe" /tray"#;
        let found = |everyone| Some((everyone, false, command.to_owned()));
        assert_eq!(read(&trigger(""), run), found(true));
        assert_eq!(read(&user(r"PC\Іра"), run), found(false));
        assert_eq!(read(&user(r"pc\іра"), run), found(false));
        assert_eq!(read(&(user(r"PC\Іра") + &trigger("")), run), found(true));
        // Its switch also stops what it does while the computer starts.
        let both = read(&(trigger("") + "<BootTrigger/>"), run);
        assert_eq!(both, Some((true, true, command.to_owned())));
        let off = "<BootTrigger><Enabled>false</Enabled></BootTrigger>";
        assert_eq!(read(&(trigger("") + off), run), found(true));
        // Of somebody else, switched off, at another moment, without a file.
        assert_eq!(read(&user(r"PC\Olena"), run), None);
        assert_eq!(read(&trigger("<Enabled>false</Enabled>"), run), None);
        assert_eq!(read("<BootTrigger/>", run), None);
        let part =
            "<ComHandler><ClassId>{0F87369F-A4E5-4CFC-BD3E-73E6154572DD}</ClassId></ComHandler>";
        assert_eq!(read(&trigger(""), part), None);
        assert_eq!(read(&trigger(""), &format!("{part}{run}")), found(true));
        assert!(person.is("іра") && person.is(r".\Іра"));
        assert!(!person.is("S-1-5-18") && !person.is(r"PC2\Іра"));
        Ok(())
    }

    #[test]
    fn the_tasks_of_this_computer_can_be_read() -> io::Result<()> {
        for entry in entries()? {
            assert!(entry.name.starts_with('\\') && !entry.name.starts_with(WINDOWS));
            assert!(!entry.command.is_empty());
        }
        Ok(())
    }
}
