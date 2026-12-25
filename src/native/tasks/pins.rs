//! Programs that keep their button on the taskbar while they are closed, in the
//! order of the user. The pins of Start are a separate list.
use super::AppKey;
use crate::{
    storage::{PrivateStore, Saved, Shared},
    taskbar::layout::MAX_BUTTONS,
};
use std::{
    io,
    path::{Component, Path, PathBuf},
};

pub type Store = Shared<Pins>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pin {
    pub app: AppKey,
    /// The entry of the program in Windows. Empty for a file without one.
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pins(pub Vec<Pin>);

impl Pin {
    pub fn own(app: AppKey) -> Self {
        Self {
            app,
            id: String::new(),
            name: String::new(),
        }
    }

    pub fn image(&self) -> Option<&Path> {
        match &self.app {
            AppKey::Image(path) => Some(path),
            _ => None,
        }
    }

    fn fields(&self) -> Option<[&str; 4]> {
        Some(match &self.app {
            AppKey::Files => ["files", "", "", ""],
            AppKey::Manager => ["manager", "", "", ""],
            AppKey::Image(path) => ["image", path.to_str()?, &self.id, &self.name],
            AppKey::App(app) => ["app", app, &self.id, &self.name],
            AppKey::Window(_) => return None,
        })
    }

    /// Can be written and read again. A window of an unknown program cannot.
    pub fn valid(&self) -> bool {
        self.fields()
            .is_some_and(|fields| Self::parse(&fields.join("\t")).as_ref() == Some(self))
    }

    fn parse(line: &str) -> Option<Self> {
        let fields: Vec<_> = line.split('\t').collect();
        let [kind, value, id, name] = fields[..] else {
            return None;
        };
        let bad = |s: &str| s.len() > 32768 || s.contains(char::is_control);
        if fields.iter().any(|s| bad(s)) {
            return None;
        }
        let app = match kind {
            "files" | "manager" if value.is_empty() && id.is_empty() && name.is_empty() => {
                return Some(Self::own(if kind == "files" {
                    AppKey::Files
                } else {
                    AppKey::Manager
                }));
            }
            "image" if Path::new(value).is_absolute() => AppKey::Image(PathBuf::from(value)),
            "app" if !value.is_empty() => AppKey::App(value.into()),
            _ => return None,
        };
        (!name.trim().is_empty()).then(|| Self {
            app,
            id: id.into(),
            name: name.into(),
        })
    }
}

impl Default for Pins {
    fn default() -> Self {
        Self([AppKey::Files, AppKey::Manager].map(Pin::own).into())
    }
}

impl Saved for Pins {
    const FILE: PrivateStore<Self> = PrivateStore {
        name: "pins.v1",
        lock: "pins.lock",
        limit: 1024 * 1024,
        encode,
        decode,
    };
}

fn encode(data: &Pins) -> String {
    let mut text = String::from("pins.v1\n");
    for fields in data.0.iter().filter_map(Pin::fields) {
        text += &fields.join("\t");
        text.push('\n');
    }
    text
}

fn decode(bytes: &[u8]) -> io::Result<Pins> {
    let parse = || {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut pins: Vec<Pin> = Vec::new();
        for line in text.strip_prefix("pins.v1\n")?.split_terminator('\n') {
            let pin = Pin::parse(line)?;
            if pins.len() == MAX_BUTTONS || pins.iter().any(|p| p.app == pin.app) {
                return None;
            }
            pins.push(pin);
        }
        Some(Pins(pins))
    };
    parse().ok_or_else(|| io::ErrorKind::InvalidData.into())
}

/// Many programs keep their version in the name of a folder, so an update
/// moves them. Everything else in the path has to be the same.
pub(super) fn updated(old: &Path, new: &Path) -> bool {
    if old.file_name() != new.file_name() || old.components().count() != new.components().count() {
        return false;
    }
    let version = |part: Component| {
        let text = part.as_os_str().to_str()?;
        let digit = text.find(|c: char| c.is_ascii_digit())?;
        Some(text[..digit].to_owned())
    };
    let mut different = old
        .components()
        .zip(new.components())
        .filter(|(a, b)| a != b);
    let Some((a, b)) = different.next() else {
        return false;
    };
    different.next().is_none() && version(a).is_some() && version(a) == version(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_survive_a_restart_and_damaged_lists_are_refused() {
        let pin = |app, id: &str| Pin {
            app,
            id: id.into(),
            name: "Нотатник".into(),
        };
        let image = pin(AppKey::Image(r"C:\Програми\a b.exe".into()), "");
        let store = pin(AppKey::App("Some.App_1!Main".into()), "Some.App_1!Main");
        let pins = Pins(vec![image.clone(), Pin::own(AppKey::Manager), store]);
        assert!(pins.0.iter().all(Pin::valid));
        assert_eq!(decode(encode(&pins).as_bytes()).unwrap(), pins);
        let none = Pins(Vec::new());
        assert_eq!(decode(encode(&none).as_bytes()).unwrap(), none);
        assert_ne!(none, Pins::default());
        for bad in [
            pin(AppKey::Image("a.exe".into()), ""),
            pin(AppKey::App("a\tb".into()), ""),
            Pin {
                name: " ".into(),
                ..image
            },
        ] {
            assert!(!bad.valid(), "{bad:?}");
        }
        for text in [
            "",
            "pins.v1\nfiles\t\t\t\nfiles\t\t\t\n",
            "pins.v1\nfiles\t\t\n",
            "pins.v1\nother\ta\t\tb\n",
            "pins.v1\n\n",
        ] {
            assert!(decode(text.as_bytes()).is_err(), "{text:?}");
        }
    }

    #[test]
    fn only_a_changed_version_in_one_folder_is_an_update() {
        let same = |a: &str, b: &str| updated(Path::new(a), Path::new(b));
        assert!(same(r"C:\D\app-1.0.9\D.exe", r"C:\D\app-1.0.10\D.exe"));
        assert!(same(
            r"C:\W\Note_11.2_x64__8we\n.exe",
            r"C:\W\Note_12.0_x64__8we\n.exe"
        ));
        assert!(!same(r"C:\D\app-1.0.9\D.exe", r"C:\D\app-1.0.9\D.exe"));
        assert!(!same(r"C:\D\app-1\D.exe", r"C:\D\app-2\E.exe"));
        assert!(!same(r"C:\D\app-1\D.exe", r"C:\D\new-2\D.exe"));
        assert!(!same(r"C:\D\one\D.exe", r"C:\D\two\D.exe"));
        assert!(!same(r"C:\D1\app-1\D.exe", r"C:\D2\app-2\D.exe"));
    }
}
