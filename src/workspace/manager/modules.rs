//! The modules tab of the process page. Signatures are checked in small
//! parts and only while the tab is open, because every file is read for that.
use super::{properties::Tab, *};
use crate::workspace::{controls::Rows, launch, window::Menu};
use new_win::native::{
    modules::Module,
    signature::{Signature, Trust},
};
use std::collections::HashMap;

pub(super) const FILTER: u16 = properties::MODULES;
pub(super) const LIST: u16 = FILTER + 1;
pub(super) const COUNT: u16 = FILTER + 2;

#[derive(Default)]
pub(super) struct Modules {
    /// Missing while the first reading runs.
    pub found: Option<io::Result<Vec<Module>>>,
    signed: HashMap<PathBuf, Signature>,
    checking: bool,
    selected: Option<PathBuf>,
}

/// A mark, the text and the colour of the last column of every row.
pub(super) struct Lines(pub Vec<(&'static str, Vec<String>, Option<u32>)>);
impl Rows for Lines {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn value(&self, row: usize, column: usize) -> String {
        self.0[row].1.get(column).cloned().unwrap_or_default()
    }
    fn icon(&self, row: usize) -> Option<(&'static str, u32)> {
        Some((self.0.get(row)?.0, 0xc0c0c0))
    }
    fn ruled(&self) -> bool {
        true
    }
    fn tint(&self, row: usize, column: usize) -> Option<u32> {
        let (_, text, color) = self.0.get(row)?;
        color.filter(|_| column + 1 == text.len())
    }
}

/// How many are there, or why nobody knows.
pub(super) fn count_text(
    win: &Window,
    total: Option<Option<usize>>,
    shown: usize,
    (en, uk): ([&'static str; 2], [&'static str; 3]),
    denied: &str,
) -> String {
    match total {
        None => win.tr("Reading…", "Зчитування…").into(),
        Some(None) => denied.into(),
        Some(Some(total)) if shown != total => {
            format!("{shown} {} {total}", win.tr("of", "з"))
        }
        Some(Some(total)) => format!("{total} {}", win.noun(total as u64, en, uk)),
    }
}

pub(super) fn trust(win: &Window, trust: Trust) -> &'static str {
    match trust {
        Trust::Valid => win.tr("Valid", "Дійсний"),
        Trust::Invalid => win.tr("Invalid", "Недійсний"),
        Trust::Missing => win.tr("Not signed", "Немає підпису"),
        Trust::Unknown => win.tr("Unknown", "Невідомо"),
    }
}

fn part(path: Option<&std::ffi::OsStr>) -> String {
    path.map_or_else(String::new, |p| p.to_string_lossy().into_owned())
}

impl Modules {
    pub(super) fn count(&self) -> Option<usize> {
        Some(self.found.as_ref()?.as_ref().ok()?.len())
    }

    fn all(&self) -> &[Module] {
        match &self.found {
            Some(Ok(found)) => found,
            _ => &[],
        }
    }

    /// A part of the name of the file or of its publisher.
    fn shown(&self, filter: &str) -> Vec<&Module> {
        let wanted = filter.trim().to_lowercase();
        let publisher = |m: &Module| self.signed.get(&m.path)?.publisher.clone();
        self.all()
            .iter()
            .filter(|m| {
                part(m.path.file_name()).to_lowercase().contains(&wanted)
                    || publisher(m).is_some_and(|p| p.to_lowercase().contains(&wanted))
            })
            .collect()
    }

    fn unsigned(&self) -> Vec<PathBuf> {
        let missing = |m: &&Module| !self.signed.contains_key(&m.path);
        let paths = self.all().iter().filter(missing).map(|m| m.path.clone());
        paths.take(16).collect()
    }

    pub(super) fn render(&self, win: &Window) {
        let shown = self.shown(&win.value(FILTER));
        let rows = shown.iter().map(|m| {
            let signed = self.signed.get(&m.path);
            let state = signed.map_or(
                win.tr("Checking…", "Перевіряється…"),
                |s| trust(win, s.trust),
            );
            let publisher = signed.and_then(|s| s.publisher.clone());
            let folder = part(m.path.parent().map(Path::as_os_str));
            let text = vec![
                part(m.path.file_name()),
                format!("{}\\", folder.trim_end_matches('\\')),
                publisher.unwrap_or_else(|| "—".into()),
                m.version.clone().unwrap_or_else(|| "—".into()),
                state.into(),
            ];
            let color = match signed.map(|s| s.trust) {
                Some(Trust::Valid) => 0x6be1bd,
                Some(Trust::Invalid) => 0xffa8b0,
                _ => 0xaeaeae,
            };
            ("\u{e74c}", text, Some(color))
        });
        let selected = self.selected.as_ref();
        let selected = selected.and_then(|path| shown.iter().position(|m| m.path == *path));
        win.rows(LIST, Rc::new(Lines(rows.collect())), selected, false);
        let text = count_text(
            win,
            self.found.as_ref().map(|_| self.count()),
            shown.len(),
            (["module", "modules"], ["модуль", "модулі", "модулів"]),
            win.tr(
                "Windows does not show the modules of this process.",
                "Windows не показує модулів цього процесу.",
            ),
        );
        win.text(COUNT, &text);
    }

    fn select(&mut self, win: &Window) {
        let shown = self.shown(&win.value(FILTER));
        let row = win.selection(LIST).and_then(|n| shown.get(n));
        self.selected = row.map(|m| m.path.clone());
    }
}

impl Manager {
    pub(super) fn show_modules(&mut self, win: &Window, key: Key, found: io::Result<Vec<Module>>) {
        if let Some(page) = self.properties.as_mut().filter(|p| p.row.key == Some(key)) {
            page.modules.found = Some(found);
            page.modules.render(win);
            page.show(win);
            self.check_modules();
        }
    }

    /// Ask for the next few signatures.
    pub(super) fn check_modules(&mut self) {
        let Some(page) = &mut self.properties else {
            return;
        };
        let Some(key) = page.row.key.clone() else {
            return;
        };
        let wanted = page.modules.unsigned();
        if page.tab != Tab::Modules || page.modules.checking || wanted.is_empty() {
            return;
        }
        page.modules.checking = self.jobs.submit(move || {
            let read = |path: PathBuf| (scene::signature(&path), path);
            let found = wanted.into_iter().map(read);
            Reply::Signed(key, found.map(|(s, path)| (path, s)).collect())
        });
    }

    pub(super) fn modules_signed(
        &mut self,
        win: &Window,
        key: Key,
        found: Vec<(PathBuf, Signature)>,
    ) {
        if let Some(page) = self.properties.as_mut().filter(|p| p.row.key == Some(key)) {
            page.modules.checking = false;
            page.modules.signed.extend(found);
            page.modules.render(win);
            self.check_modules();
        }
    }

    pub(super) fn module_selected(&mut self, win: &Window) {
        if let Some(page) = &mut self.properties {
            page.modules.select(win);
        }
    }

    pub(super) fn module_menu(&mut self, win: &Window, point: Option<POINT>) -> Result<()> {
        const LOCATION: u16 = 1;
        const COPY: u16 = 2;
        self.module_selected(win);
        let index = win.selection(LIST);
        let chosen = self
            .properties
            .as_ref()
            .and_then(|p| p.modules.selected.clone());
        let (Some(index), Some(path)) = (index, chosen) else {
            return Ok(());
        };
        if point.is_some_and(|p| win.row_at(LIST, p) != Some(index)) {
            return Ok(());
        }
        let mut menu = Menu::default();
        let label = win.tr("Open file location", "Відкрити розташування файла");
        menu.action(LOCATION, label).mark("\u{e8b7}");
        menu.action(COPY, win.tr("Copy path", "Копіювати шлях"))
            .mark("\u{e8c8}");
        let Some(at) = point.or_else(|| win.row_anchor(LIST, Some(index))) else {
            return Ok(());
        };
        match menu.at(win, at)? {
            LOCATION => launch(win, "--select", Some(&path)),
            COPY => crate::clipboard::copy(win.handle, &path.to_string_lossy())?,
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modules_are_found_by_name_and_publisher_and_signed_in_parts() {
        let module = |name: &str| Module {
            path: format!(r"C:\App\{name}").into(),
            version: None,
        };
        let mut m = Modules {
            found: Some(Ok(vec![module("app.exe"), module("Render.dll")])),
            ..Default::default()
        };
        assert_eq!((m.shown("").len(), m.unsigned().len()), (2, 2));
        assert_eq!(m.shown(" RENDER ")[0].path, module("Render.dll").path);
        assert!(m.shown("contoso").is_empty());
        let publisher = Some("Contoso Ltd".into());
        let trust = Trust::Valid;
        m.signed
            .insert(module("app.exe").path, Signature { trust, publisher });
        assert_eq!(m.shown("contoso")[0].path, module("app.exe").path);
        assert_eq!(m.unsigned(), [module("Render.dll").path]);
        m.found = Some(Err(io::ErrorKind::PermissionDenied.into()));
        assert!(m.count().is_none() && m.shown("").is_empty());
    }
}
