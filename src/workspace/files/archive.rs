//! "Extract…" for an archive: a look inside, the question where to, and a
//! check of the password. The files themselves go through the transfers.
use super::*;
use crate::message::{
    extract::{self, Answer, Question},
    pack,
};
use new_win::native::archive::{self, Chosen, Fault, Summary};
use shell::{operations::Source, transfer::Pack};
use std::time::Duration;

/// A packed tar can take minutes only to count its files.
const LOOK: Duration = Duration::from_millis(500);

pub(super) struct Asked {
    pub path: PathBuf,
    pub folder: PathBuf,
    pub summary: Summary,
    /// Only between the question and the extraction.
    pub secret: Option<String>,
    /// Nothing means everything.
    pub chosen: Option<Chosen>,
}

pub(super) enum Step {
    Inspected(PathBuf, archive::Result<Summary>),
    Unlocked(Asked, archive::Result<()>),
    Counted(Vec<Source>, Summary),
    /// For the page with the contents.
    Page(Token, browse::Done),
}

/// Next to the archive, in a folder with its name.
pub(super) fn beside(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    let stem = archive::stem(name)?.trim_end_matches(['.', ' ']);
    let stem = if stem.is_empty() { "archive" } else { stem };
    Some(path.with_file_name(stem))
}

/// Goes through the folders for a short time only.
fn measure(sources: &[Source]) -> Summary {
    let mut found = Summary::default();
    let start = std::time::Instant::now();
    let mut queue: Vec<_> = sources.iter().map(|s| s.path().to_owned()).collect();
    while let Some(path) = queue.pop() {
        if start.elapsed() > LOOK {
            found.more = true;
            break;
        }
        // What cannot be read is told when the archive is made.
        let Ok(data) = path.symlink_metadata() else {
            continue;
        };
        if data.is_dir() {
            let inside = std::fs::read_dir(path).into_iter().flatten();
            queue.extend(inside.flatten().map(|entry| entry.path()));
        } else if data.is_file() {
            found.files += 1;
            found.size += data.len();
        }
    }
    found
}

/// One item gives its own name, several take that of their folder.
fn suggestion(paths: &[&Path]) -> String {
    let name = match paths {
        [one] if !one.is_dir() => one.file_stem(),
        [one] => one.file_name(),
        all => all.first().and_then(|p| p.parent()?.file_name()),
    };
    let name = name.map(|name| name.to_string_lossy().into_owned());
    name.unwrap_or_else(|| "Archive".into())
}

/// "3 files   ·   2 MB"
pub(super) fn contents(win: &Window, summary: &Summary) -> String {
    let noun = win.noun(
        summary.files as u64,
        ["file", "files"],
        ["файл", "файли", "файлів"],
    );
    let more = if summary.more { "+" } else { "" };
    let mut text = format!("{}{more} {noun}", summary.files);
    if summary.size > 0 && !summary.more {
        text += &format!("   ·   {}", bytes(summary.size, win.uk()));
    }
    text
}

pub(super) fn explain(win: &Window, fault: &Fault) -> String {
    match fault {
        Fault::Missing => win.tr(
            "this Windows has no built-in library for archives",
            "у цій Windows немає вбудованого засобу для архівів",
        ),
        Fault::Unknown => win.tr(
            "this is not an archive that can be opened here",
            "це не архів, який можна тут відкрити",
        ),
        Fault::Password => win.tr(
            "could not be opened with this password",
            "не вдалося відкрити з цим паролем",
        ),
        Fault::Locked => win.tr(
            "protected in a way that Windows cannot open",
            "захищено способом, який Windows не відкриває",
        ),
        Fault::Unsupported => win.tr(
            "packed in a way that Windows cannot read",
            "стиснуто способом, який Windows не читає",
        ),
        Fault::Damaged => win.tr("damaged", "пошкоджено"),
        Fault::Os(code) => return crate::message::reason(&io::Error::from_raw_os_error(*code)),
    }
    .into()
}

/// What is about to be written, and the free space of the drive it goes to.
pub(super) fn with_space(win: &Window, mut text: String, folder: &Path) -> String {
    if let Some(drive) = drives::letter(folder)
        && let Some((free, _)) = local::volume_space(drive)
    {
        let word = win.tr("free on", "вільно на");
        let free = bytes(free, win.uk());
        text += &format!("   ·   {word} {}: {free}", char::from(drive));
    }
    text
}

impl Files {
    pub(super) fn is_archive(&self) -> bool {
        let known = |e: &new_win::files::Entry| {
            !e.folder && archive::stem(&e.name.to_string_lossy()).is_some()
        };
        self.pane().entry().is_some_and(known)
    }

    pub(super) fn submit_archive(
        &self,
        win: &Window,
        work: impl FnOnce() -> Step + Send + 'static,
    ) {
        if !self.jobs.submit(move || Reply::Archive(Box::new(work()))) {
            win.error(win.tr("Could not start the operation", "Не вдалося розпочати дію"));
        }
    }

    pub(super) fn extract(&self, win: &Window, path: PathBuf) {
        self.submit_archive(win, move || {
            let found = archive::inspect(&path, LOOK, || false);
            Step::Inspected(path, found)
        });
    }

    pub(super) fn pack(&self, win: &Window, sources: Vec<Source>) {
        self.submit_archive(win, move || {
            let summary = measure(&sources);
            Step::Counted(sources, summary)
        });
    }

    fn ask_pack(&mut self, win: &Window, sources: Vec<Source>, summary: &Summary) {
        let paths: Vec<_> = sources.iter().map(Source::path).collect();
        let Some(folder) = paths.first().and_then(|p| p.parent()) else {
            return;
        };
        let folder = folder.to_owned();
        let question = pack::Question {
            name: &suggestion(&paths),
            folder: &folder,
            about: &contents(win, summary),
        };
        win.finish_page();
        let answer = match pack::show(win.handle, win.uk(), &question) {
            Ok(Some(answer)) => answer,
            Ok(None) => return,
            Err(error) => return win.error(&error.message()),
        };
        let pack = Pack {
            name: answer.name,
            format: answer.format,
            level: answer.level,
        };
        self.start_packing(win, sources, answer.folder, pack, answer.secret);
    }

    pub(super) fn archive_ready(&mut self, win: &Window, step: Step) {
        match step {
            Step::Inspected(path, Ok(summary)) => {
                if let Some(folder) = beside(&path) {
                    let asked = Asked {
                        path,
                        folder,
                        summary,
                        secret: None,
                        chosen: None,
                    };
                    self.ask_archive(win, asked, "");
                }
            }
            Step::Page(token, done) => self.browse_ready(win, &token, done),
            Step::Counted(sources, summary) => self.ask_pack(win, sources, &summary),
            Step::Unlocked(asked, Ok(())) => {
                self.start_unpacking(win, asked.path, asked.folder, asked.secret, asked.chosen);
            }
            Step::Unlocked(asked, Err(Fault::Password)) => {
                let failure = win.tr(
                    "Could not open the archive with this password",
                    "Не вдалося відкрити архів із цим паролем",
                );
                self.ask_archive(win, asked, failure);
            }
            Step::Inspected(path, Err(fault)) | Step::Unlocked(Asked { path, .. }, Err(fault)) => {
                let title = win.tr("The archive cannot be opened", "Архів не відкрито");
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                win.error(&format!("{title}\n{name}: {}", explain(win, &fault)));
            }
        }
    }

    pub(super) fn ask_archive(&mut self, win: &Window, mut asked: Asked, failure: &str) {
        let name = asked.path.file_name().unwrap_or_default();
        let verb = win.tr("Extract", "Розпакувати");
        let title = format!("{verb} {}", name.to_string_lossy());
        let count = contents(win, &asked.summary);
        let about = |folder: &Path| with_space(win, count.clone(), folder);
        let question = Question {
            title: &title,
            folder: Some(&asked.folder),
            phone: false,
            locked: asked.summary.locked,
            failure,
            about: &about,
        };
        win.finish_page();
        let Answer { folder, secret } = match extract::show(win.handle, win.uk(), &question) {
            Ok(Some(answer)) => answer,
            Ok(None) => return,
            Err(error) => return win.error(&error.message()),
        };
        asked.folder = folder;
        let Some(secret) = secret else {
            return self.start_unpacking(win, asked.path, asked.folder, asked.secret, asked.chosen);
        };
        self.submit_archive(win, move || {
            let opened = archive::unlock(&asked.path, &secret);
            asked.secret = Some(secret);
            Step::Unlocked(asked, opened)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contents_go_next_to_the_archive() {
        let to = |name: &str| beside(&Path::new(r"D:\a").join(name));
        assert_eq!(to("Звіт.tar.gz"), Some(r"D:\a\Звіт".into()));
        assert_eq!(to("one. .zip"), Some(r"D:\a\one".into()));
        assert_eq!(to("...7z"), Some(r"D:\a\archive".into()));
        assert_eq!(to("one.txt"), None);
    }
}
