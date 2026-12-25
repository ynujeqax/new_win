//! The Share window of Windows. It lists the programs and people, and sends
//! nothing until the user picks one of them there.
use super::operations::Source;
use std::io;
use windows::{
    ApplicationModel::DataTransfer::{DataPackage, DataRequestedEventArgs, DataTransferManager},
    Foundation::TypedEventHandler,
    Storage::{IStorageItem, StorageFile},
    Win32::{Foundation::HWND, UI::Shell::IDataTransferManagerInterop},
    core::{AgileReference, HSTRING, Interface, Ref, Result, factory},
};
use windows_collections::IIterable;

/// Files that were checked and opened for sharing.
pub struct Files(Vec<AgileReference<StorageFile>>);

/// Runs on a worker: a file in the cloud or on a slow drive takes time.
pub fn prepare(sources: &[Source]) -> io::Result<Files> {
    sources.iter().try_for_each(Source::verify)?;
    let open = |source: &Source| {
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(source.path()))?;
        AgileReference::new(&file.join()?)
    };
    let files: Result<Vec<_>> = sources.iter().map(open).collect();
    Ok(Files(files?))
}

fn fill(package: &DataPackage, files: &Files) -> Result<()> {
    let files: Result<Vec<_>> = files.0.iter().map(AgileReference::resolve).collect();
    let files = files?;
    let first = files.first().map(StorageFile::Name).transpose()?;
    let mut title = first.unwrap_or_default();
    if files.len() > 1 {
        title = HSTRING::from(format!("{title} + {}", files.len() - 1));
    }
    package.Properties()?.SetTitle(&title)?;
    let items: Result<Vec<Option<IStorageItem>>> =
        files.iter().map(|file| file.cast().map(Some)).collect();
    package.SetStorageItemsReadOnly(&IIterable::from(items?))
}

/// The window asks for the files after it has opened, so this stays alive.
pub struct Session {
    manager: DataTransferManager,
    token: i64,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.manager.RemoveDataRequested(self.token);
    }
}

/// Called on the thread of the window.
pub fn show(owner: HWND, files: Files) -> Result<Session> {
    let interop = factory::<DataTransferManager, IDataTransferManagerInterop>()?;
    let manager: DataTransferManager = unsafe { interop.GetForWindow(owner)? };
    let token = manager.DataRequested(&TypedEventHandler::new(
        move |_, args: Ref<DataRequestedEventArgs>| match args.as_ref() {
            Some(args) => fill(&args.Request()?.Data()?, &files),
            None => Ok(()),
        },
    ))?;
    let session = Session { manager, token };
    unsafe { interop.ShowShareUIForWindow(owner)? };
    Ok(session)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use windows::ApplicationModel::DataTransfer::StandardDataFormats;

    // The package is only read back. No window opens and nothing is sent.
    #[test]
    fn a_package_holds_exactly_the_chosen_files() -> io::Result<()> {
        let root = std::env::temp_dir().join(format!("nw-share-{}", std::process::id()));
        fs::create_dir_all(&root)?;
        let paths = ["один.txt", "two.png"].map(|name| root.join(name));
        for path in &paths {
            fs::write(path, "data")?;
        }
        let mut sources = paths.clone().map(Source::Named).to_vec();
        let package = DataPackage::new()?;
        fill(&package, &prepare(&sources)?)?;
        let view = package.GetView()?;
        assert!(view.Contains(&StandardDataFormats::StorageItems()?)?);
        assert_eq!(view.Properties()?.Title()?.to_string(), "один.txt + 1");
        let found: Vec<_> = view
            .GetStorageItemsAsync()?
            .join()?
            .into_iter()
            .map(|item| item.Path().unwrap().to_string())
            .collect();
        assert_eq!(found, paths.map(|path| path.display().to_string()));

        // One missing file stops all of them.
        sources.push(Source::Named(root.join("absent.txt")));
        assert!(prepare(&sources).is_err());
        fs::remove_dir_all(root)
    }
}
