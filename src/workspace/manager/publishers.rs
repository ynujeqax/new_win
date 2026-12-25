//! Who signed the programs that start at sign-in. The list itself comes first,
//! the signatures follow one by one: each check reads a whole file.
use super::*;
use new_win::native::signature::{Signature, Trust};
use std::collections::HashMap;

/// Windows names itself on the drivers of others that it has checked.
pub(super) fn vouched(name: &str) -> bool {
    name == "Microsoft Windows Hardware Compatibility Publisher"
}

#[derive(Default)]
pub(super) struct Publishers {
    known: HashMap<PathBuf, Signature>,
    waiting: Vec<PathBuf>,
    checking: bool,
}

impl Publishers {
    /// None stands for a program that cannot be found.
    pub(super) fn text(&self, win: &Window, program: Option<&Path>) -> Option<String> {
        let Some(signature) = self.known.get(program?) else {
            return Some(win.tr("Checking…", "Перевіряється…").into());
        };
        let state = match signature.trust {
            // Alone in the column of publishers the word would say too little.
            Trust::Invalid => win.tr("Invalid signature", "Недійсний підпис"),
            trust => modules::trust(win, trust),
        };
        Some(signature.publisher.clone().unwrap_or_else(|| state.into()))
    }

    /// Whether the program is known not to come from Microsoft.
    pub(super) fn foreign(&self, program: &Path) -> bool {
        self.known.get(program).is_some_and(|signature| {
            let name = signature.publisher.as_deref().unwrap_or_default();
            name != "Microsoft" && !name.starts_with("Microsoft ") || vouched(name)
        })
    }

    /// A name for the list is still on its way.
    pub(super) fn wanting(&self) -> bool {
        self.checking && self.waiting.iter().any(|p| !self.known.contains_key(p))
    }

    /// A file can change, so every reading of the list checks it again. The
    /// last answer stays visible meanwhile.
    fn ask(&mut self, programs: Vec<PathBuf>) {
        self.waiting.clear();
        for program in programs {
            if !self.waiting.contains(&program) {
                self.waiting.push(program);
            }
        }
        self.waiting.reverse();
    }
}

impl Manager {
    pub(super) fn ask_publishers(&mut self, programs: Vec<PathBuf>) {
        self.sections.publishers.ask(programs);
        self.check_publisher();
    }

    /// One more program. What is already known stays.
    pub(super) fn ask_publisher(&mut self, program: PathBuf) {
        let publishers = &mut self.sections.publishers;
        if !publishers.known.contains_key(&program) && !publishers.waiting.contains(&program) {
            publishers.waiting.push(program);
            self.check_publisher();
        }
    }

    fn check_publisher(&mut self) {
        let publishers = &mut self.sections.publishers;
        if publishers.checking {
            return;
        }
        let Some(program) = publishers.waiting.pop() else {
            return;
        };
        publishers.checking = self.jobs.submit(move || {
            let found = scene::signature(&program);
            Reply::Publisher(program, found)
        });
    }

    pub(super) fn publisher_known(&mut self, win: &Window, program: PathBuf, found: Signature) {
        let publishers = &mut self.sections.publishers;
        publishers.checking = false;
        let before = publishers.known.insert(program, found.clone());
        if before != Some(found) {
            self.show_launch(win);
            self.user_detail(win);
        }
        self.check_publisher();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_publisher_is_named_only_when_the_signature_is_valid() -> Result<()> {
        let win = Window::isolated(Surface::Manager)?;
        let mut p = Publishers::default();
        let (a, b) = (PathBuf::from(r"C:\a.exe"), PathBuf::from(r"C:\b.exe"));
        assert_eq!(p.text(&win, None), None);
        assert_eq!(p.text(&win, Some(&a)).unwrap(), "Checking…");
        p.ask(vec![a.clone(), b.clone(), a.clone()]);
        assert_eq!(p.waiting, [b, a.clone()], "each file once");
        for (trust, publisher, text) in [
            (Trust::Valid, Some("Contoso Ltd"), "Contoso Ltd"),
            (Trust::Missing, None, "Not signed"),
            (Trust::Invalid, None, "Invalid signature"),
            (Trust::Unknown, None, "Unknown"),
        ] {
            let publisher = publisher.map(str::to_owned);
            p.known.insert(a.clone(), Signature { trust, publisher });
            assert_eq!(p.text(&win, Some(&a)).unwrap(), text);
        }
        Ok(())
    }
}
