//! "Copy path" copies the displayed address as text. No activation, filesystem
//! probing, quoting, or file-transfer clipboard formats are involved.
use super::*;

const MAX_TEXT: usize = 16 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Problem {
    Invalid,
    TooLarge,
    Clipboard,
}

fn absolute(path: &Path) -> std::result::Result<&str, Problem> {
    path.to_str()
        .filter(|s| path.is_absolute() && !s.contains(['\0', '\r', '\n']))
        .ok_or(Problem::Invalid)
}

// A folder has one prefix for all. Validate it once, then append each native
// leaf without allocating a PathBuf.
fn append(
    text: &mut String,
    prefix: &str,
    name: &std::ffi::OsStr,
) -> std::result::Result<(), Problem> {
    let name = name
        .to_str()
        .filter(|s| {
            !matches!(*s, "" | "." | "..") && !s.contains(['\0', '\r', '\n', '\\', '/', ':'])
        })
        .ok_or(Problem::Invalid)?;
    let sep = if text.is_empty() { "" } else { "\r\n" };
    if prefix.len() + name.len() + sep.len() > MAX_TEXT - text.len() {
        return Err(Problem::TooLarge);
    }
    text.push_str(sep);
    text.push_str(prefix);
    text.push_str(name);
    Ok(())
}

impl Subject {
    pub(super) fn text(&self, pane: &Pane) -> std::result::Result<String, Problem> {
        let folder = pane.location.folder().ok_or(Problem::Invalid)?;
        match self {
            Self::Background => single(folder),
            Self::Item(path) => single(path),
            Self::Group(rows) => {
                if rows.len() < 2 || !pane.view.multiple() {
                    return Err(Problem::Invalid);
                }
                let folder = folder.join("");
                let prefix = absolute(&folder)?;
                let mut text = String::new();
                for &row in rows {
                    let index = pane.view.index(row).ok_or(Problem::Invalid)?;
                    let entry = pane.view.entry(row).ok_or(Problem::Invalid)?;
                    let elsewhere = match pane.found(index) {
                        Some(item) => Some(item.path().to_owned()),
                        None => entry.is_common().then(|| entry.path(&folder)),
                    };
                    if let Some(path) = elsewhere {
                        let (parent, name) = path
                            .parent()
                            .zip(path.file_name())
                            .ok_or(Problem::Invalid)?;
                        append(&mut text, absolute(&parent.join(""))?, name)?;
                        continue;
                    }
                    append(&mut text, prefix, &entry.name)?;
                }
                Ok(text)
            }
        }
    }
}

fn deliver(
    text: std::result::Result<String, Problem>,
    copy: impl FnOnce(&str) -> bool,
) -> std::result::Result<(), Problem> {
    if copy(&text?) {
        Ok(())
    } else {
        Err(Problem::Clipboard)
    }
}

/// Tells the reason when it returns false.
pub(super) fn copy(win: &Window, text: std::result::Result<String, Problem>) -> bool {
    let done = deliver(text, |value| {
        crate::clipboard::copy(win.handle, value).is_ok()
    });
    if let Err(problem) = &done {
        win.error(match problem {
            Problem::Invalid => win.tr(
                "One or more paths cannot be represented as text. Nothing was copied.",
                "Не всі шляхи можна подати текстом. Нічого не скопійовано.",
            ),
            Problem::TooLarge => win.tr(
                "The list of paths is too large. Select fewer items.",
                "Список шляхів завеликий. Виберіть менше об’єктів.",
            ),
            Problem::Clipboard => win.tr(
                "Could not copy to the clipboard. Try again.",
                "Не вдалося записати в буфер обміну. Спробуйте ще раз.",
            ),
        });
    }
    done.is_ok()
}

pub(super) fn single(path: &Path) -> std::result::Result<String, Problem> {
    let value = absolute(path)?;
    if value.len() > MAX_TEXT {
        return Err(Problem::TooLarge);
    }
    Ok(value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStringExt;

    #[test]
    fn copy_is_explicit_lossless_and_all_or_nothing() {
        let mut received = String::new();
        for path in [
            PathBuf::from("Home"),
            PathBuf::from("C:\\folder\r\nwrong"),
            PathBuf::from("C:\\bad\0name"),
            PathBuf::from(OsString::from_wide(&[67, 58, 92, 0xd800])),
        ] {
            assert_eq!(
                deliver(single(&path), |_| panic!("no clipboard access")),
                Err(Problem::Invalid)
            );
        }
        for path in [
            r"C:\",
            r"\\server\share\folder & file",
            r"D:\Шлях з пробілами\Текстури #7 + 12%",
        ] {
            deliver(single(Path::new(path)), |text| {
                text.clone_into(&mut received);
                true
            })
            .unwrap();
            assert_eq!(received, path);
        }
        assert_eq!(
            deliver(single(Path::new(r"C:\")), |_| false),
            Err(Problem::Clipboard)
        );
        let mut text = "x".repeat(MAX_TEXT - 6);
        append(&mut text, r"C:\", "a".as_ref()).unwrap();
        assert_eq!(text.len(), MAX_TEXT);
        let overflow = append(&mut text, r"D:\", "b".as_ref()).map(|()| text);
        assert_eq!(
            deliver(overflow, |_| panic!("no partial copy")),
            Err(Problem::TooLarge)
        );
    }

    #[test]
    fn group_paths_match_native_join_and_reject_non_leaves() {
        let leaf = "файл + 5% 🎨.txt";
        for base in [
            r"C:\",
            r"C:\Проєкт",
            r"C:\Проєкт\",
            r"\\server\share",
            r"\\server\share\folder",
            r"\\?\C:\long\folder",
            "D:/folder/",
        ] {
            let base = Path::new(base);
            let prefix = base.join("");
            let mut text = String::new();
            append(&mut text, absolute(&prefix).unwrap(), leaf.as_ref()).unwrap();
            assert_eq!(text, base.join(leaf).to_str().unwrap(), "{base:?}");
        }
        for name in ["", ".", "..", "C:file", "x\r\n", r"one\two", "a/b"] {
            let mut text = String::from("one");
            assert_eq!(
                append(&mut text, r"C:\", name.as_ref()),
                Err(Problem::Invalid)
            );
            assert_eq!(text, "one");
        }
    }

    #[test]
    fn a_virtual_page_has_no_folder_to_invent_a_path_for() -> Result<()> {
        let win = Window::isolated(Surface::Files)?;
        assert_eq!(
            Subject::Background.text(&Pane::home(&win)),
            Err(Problem::Invalid)
        );
        Ok(())
    }
}
