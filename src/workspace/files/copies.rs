//! Copies of the selected pictures in another format or size. Each one stands
//! beside its picture, which stays as it is.
use super::{operations::Finished, *};
use crate::workspace::window::Menu;
use local::image::{self, Wanted};
use shell::{operations::Source, rename::Report, templates::Template, undo::Undo};

/// The number of the row counts from one.
pub(super) const ROWS: u16 = 19_880;
pub(super) const ROWS_END: u16 = ROWS + 1 + Wanted::ALL.len() as u16;

/// The first name for the copy, without its extension.
fn stem(path: &Path, wanted: Wanted, (w, h): (u32, u32)) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    match wanted {
        Wanted::Half => format!("{stem} {w}x{h}"),
        _ => stem.into_owned(),
    }
}

/// The name of the new file.
fn copy(source: &Source, wanted: Wanted) -> io::Result<PathBuf> {
    let item = match source {
        Source::Listed(row) => row.item().ok_or(io::ErrorKind::Unsupported)?,
        Source::Found(item) => item.clone(),
        Source::Named(_) => return Err(io::ErrorKind::Unsupported.into()),
    };
    let (bytes, size) = image::copied(&item, wanted)?;
    let folder = item.path().parent().ok_or(io::ErrorKind::InvalidInput)?;
    let file = Template::with(wanted.extension(item.path()), bytes);
    let name = file.create(folder, &stem(item.path(), wanted, size))?;
    Ok(folder.join(name))
}

impl Files {
    /// Whether the selection is only pictures, and what can be made of them.
    fn wanted_copies(&self) -> Vec<Wanted> {
        let pane = self.pane();
        let rows = &pane.selection.rows;
        let picture = |&row: &usize| pane.view.entry(row).is_some_and(image::supported);
        if self.preview.is_some() || !pane.ready() || pane.is_page() || rows.is_empty() {
            return Vec::new();
        }
        if !rows.iter().all(picture) {
            return Vec::new();
        }
        let suits = |wanted: &Wanted| {
            let mut entries = rows.iter().filter_map(|&row| pane.view.entry(row));
            entries.any(|entry| wanted.suits(Path::new(&entry.name)))
        };
        Wanted::ALL.into_iter().filter(suits).collect()
    }

    pub(super) fn copies_command(&self, win: &Window, menu: &mut Menu) {
        let wanted = self.wanted_copies();
        if wanted.is_empty() {
            return;
        }
        let mut rows = Menu::default();
        for (id, one) in (1..).zip(Wanted::ALL) {
            if wanted.contains(&one) {
                let name = match one {
                    Wanted::Jpeg => win.tr("As JPEG", "У форматі JPEG"),
                    Wanted::Png => win.tr("As PNG", "У форматі PNG"),
                    Wanted::Half => win.tr("Half the size", "Удвічі меншу"),
                };
                rows.action(id, name);
            }
        }
        menu.sub(win.tr("Save a copy", "Зберегти копію"), ROWS, rows)
            .mark("\u{e91b}");
    }

    pub(super) fn copy_pictures(&mut self, win: &Window, row: u16) {
        let wanted = usize::from(row)
            .checked_sub(1)
            .and_then(|n| Wanted::ALL.get(n));
        let (Some(&wanted), Some(mut sources)) = (wanted, self.sources(win)) else {
            return;
        };
        sources.retain(|source| wanted.suits(source.path()));
        let folder = self.pane().location.path.clone();
        self.submit(win, move || {
            let (mut report, mut undo) = (Report::default(), Undo::default());
            let mut last = None;
            for source in &sources {
                match copy(source, wanted) {
                    Ok(path) => {
                        report.done += 1;
                        last = path
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned());
                        undo.extend(Undo::created(path));
                    }
                    Err(error) => {
                        let name = source.path().file_name().unwrap_or_default();
                        report
                            .failed
                            .push((name.to_string_lossy().into_owned(), error));
                    }
                }
            }
            Reply::Changed(Box::new(Finished::copied(folder, report, last, undo)))
        });
    }
}

#[cfg(test)]
mod tests;
