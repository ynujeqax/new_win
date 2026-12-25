//! Common item dialogs return a path and perform no read or write themselves.
use super::shell::take_string;
use std::path::PathBuf;
use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND},
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
        UI::Shell::{Common::COMDLG_FILTERSPEC, *},
    },
    core::{Result, w},
};

pub fn preferences(owner: HWND, save: bool, uk: bool) -> Result<Option<PathBuf>> {
    select(owner, uk, Choice::Preferences { save })
}

pub fn local_file(owner: HWND, uk: bool) -> Result<Option<PathBuf>> {
    select(owner, uk, Choice::File)
}

/// A file to open. Nothing starts here.
pub fn program(owner: HWND, uk: bool) -> Result<Option<PathBuf>> {
    select(owner, uk, Choice::Program)
}

/// A file that stays where it is. Only its place is remembered.
pub fn favorite(owner: HWND, uk: bool) -> Result<Option<PathBuf>> {
    select(owner, uk, Choice::Favorite)
}

pub fn search_folder(owner: HWND, uk: bool) -> Result<Option<PathBuf>> {
    select(owner, uk, Choice::Folder)
}

enum Choice {
    Preferences { save: bool },
    File,
    Program,
    Favorite,
    Folder,
}

fn select(owner: HWND, uk: bool, choice: Choice) -> Result<Option<PathBuf>> {
    let save = matches!(choice, Choice::Preferences { save: true });
    unsafe {
        let class = if save {
            &FileSaveDialog
        } else {
            &FileOpenDialog
        };
        let dialog: IFileDialog = CoCreateInstance(class, None, CLSCTX_INPROC_SERVER)?;
        let flags = dialog.GetOptions()?
            | FOS_FORCEFILESYSTEM
            | FOS_DONTADDTORECENT
            | FOS_NOCHANGEDIR
            | FOS_NODEREFERENCELINKS
            | FOS_PATHMUSTEXIST;
        dialog.SetOptions(
            flags
                | if save {
                    FOS_OVERWRITEPROMPT | FOS_NOREADONLYRETURN | FOS_STRICTFILETYPES
                } else if matches!(choice, Choice::Folder) {
                    FOS_PICKFOLDERS
                } else {
                    FOS_FILEMUSTEXIST
                },
        )?;
        if matches!(choice, Choice::Preferences { .. }) {
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                pszName: if uk {
                    w!("Налаштування new_win")
                } else {
                    w!("new_win preferences")
                },
                pszSpec: w!("*.newwin"),
            }])?;
            dialog.SetDefaultExtension(w!("newwin"))?;
            if save {
                dialog.SetFileName(w!("new_win.newwin"))?;
            }
            dialog.SetTitle(match (save, uk) {
                (true, true) => w!("Експорт налаштувань"),
                (false, true) => w!("Імпорт налаштувань"),
                (true, false) => w!("Export preferences"),
                (false, false) => w!("Import preferences"),
            })?;
        } else if matches!(choice, Choice::Folder) {
            dialog.SetTitle(if uk {
                w!("Виберіть локальну папку")
            } else {
                w!("Choose a local folder")
            })?;
        } else if matches!(choice, Choice::Program) {
            dialog.SetTitle(if uk {
                w!("Виберіть, що відкрити")
            } else {
                w!("Select what to open")
            })?;
        } else if matches!(choice, Choice::Favorite) {
            dialog.SetTitle(if uk {
                w!("Виберіть файл для обраного")
            } else {
                w!("Choose a file for Favorites")
            })?;
        } else {
            dialog.SetTitle(if uk {
                w!("Виберіть файл для перевірки")
            } else {
                w!("Select a file to check")
            })?;
        }
        if let Err(e) = dialog.Show(Some(owner)) {
            if e.code() == ERROR_CANCELLED.to_hresult() {
                return Ok(None);
            }
            return Err(e);
        }
        let value = take_string(dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?)?;
        Ok(Some(PathBuf::from(value)))
    }
}
