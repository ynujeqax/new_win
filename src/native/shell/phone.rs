//! Phones and cameras on USB. Windows shows them as folders that have no path,
//! so every item is found again by what Windows calls it, never by its name.
use super::*;
use crate::native::local::image::Bitmap;
use std::{
    io::{self, Read},
    time::{Duration, SystemTime},
};
use windows::{
    Win32::{
        Devices::DeviceAndDriverInstallation::*,
        Foundation::{E_POINTER, PROPERTYKEY},
        System::{
            Com::IStream,
            SystemServices::{SFGAO_FOLDER, SFGAO_STREAM},
        },
        UI::Shell::Common::ITEMIDLIST,
    },
    core::{GUID, Interface},
};

/// The kind of device that has files but no drive letter.
pub const PORTABLE: GUID = GUID::from_u128(0x6ac27878_a6fa_4155_ba85_f98f491d4f33);
/// The kind that gets a drive letter.
pub const VOLUME: GUID = GUID::from_u128(0x53f5630d_b6bf_11d0_94f2_00a0c91efb8b);

const fn key(fmtid: u128, pid: u32) -> PROPERTYKEY {
    PROPERTYKEY {
        fmtid: GUID::from_u128(fmtid),
        pid,
    }
}
const STORAGE: u128 = 0xb725f130_47ef_101a_a5f1_02608c9eebac;
const SIZE: PROPERTYKEY = key(STORAGE, 12);
const MODIFIED: PROPERTYKEY = key(STORAGE, 14);
const FILE_NAME: PROPERTYKEY = key(0x41cf5ae0_f75a_4806_bd87_59c7d9248eb9, 100);
const EXTENSION: PROPERTYKEY = key(0xe4f10a3c_49e6_405d_8288_a23bd4eeaa6c, 100);
const FREE: PROPERTYKEY = key(0x9b174b35_40ff_11d2_a27e_00c04fc30871, 2);
const CAPACITY: PROPERTYKEY = key(0x9b174b35_40ff_11d2_a27e_00c04fc30871, 3);

/// The whole list of identifiers that leads to an item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Id(Vec<u8>);

impl Id {
    fn of(item: &IShellItem) -> Result<Self> {
        unsafe {
            let list = SHGetIDListFromObject(item)?;
            let size = ILGetSize(Some(list)) as usize;
            let bytes = std::slice::from_raw_parts(list.cast::<u8>(), size).to_vec();
            CoTaskMemFree(Some(list.cast()));
            Ok(Self(bytes))
        }
    }

    fn item(&self) -> Result<IShellItem2> {
        unsafe { SHCreateItemFromIDList(self.0.as_ptr().cast::<ITEMIDLIST>()) }
    }

    /// For tests: an archive has items without a path as well.
    #[cfg(any(test, feature = "test-profile"))]
    pub fn of_path(path: &std::path::Path) -> Self {
        let _sta = Apartment::enter().unwrap();
        let raw = windows::core::HSTRING::from(path);
        Self::of(&unsafe { SHCreateItemFromParsingName(&raw, None) }.unwrap()).unwrap()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Phone {
    pub id: Id,
    /// The same as long as it is the same device.
    pub key: String,
    pub name: String,
    pub usb: bool,
}

/// What Windows does not know about an item stays unknown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    pub id: Id,
    pub name: String,
    pub folder: bool,
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
}

/// Keeps the connection open between the calls of one thread.
pub struct Session(#[allow(dead_code)] Apartment);

pub fn session() -> Result<Session> {
    Apartment::enter().map(Session)
}

/// Windows answers this at once, unlike the question about its folders.
fn connected() -> bool {
    let mut size = 0;
    let all = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
    let result =
        unsafe { CM_Get_Device_Interface_List_SizeW(&mut size, &PORTABLE, PCWSTR::null(), all) };
    // An empty list still has its end.
    result != CR_SUCCESS || size > 1
}

/// Those that are connected now.
pub fn phones() -> Result<Vec<Phone>> {
    #[cfg(feature = "test-profile")]
    if let Some(path) = std::env::var_os("NEW_WIN_TEST_PHONE") {
        let path = std::path::PathBuf::from(path);
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        return Ok(Vec::from_iter(path.exists().then(|| Phone {
            id: Id::of_path(&path),
            key: path.to_string_lossy().into_owned(),
            name: name.into_owned(),
            usb: true,
        })));
    }
    if !connected() {
        return Ok(Vec::new());
    }
    let _sta = Apartment::enter()?;
    let mut found = Vec::new();
    unsafe {
        let computer: IShellItem =
            SHGetKnownFolderItem(&FOLDERID_ComputerFolder, KF_FLAG_DEFAULT, None)?;
        let items: IEnumShellItems = computer.BindToHandler(None, &BHID_EnumItems)?;
        while let Some(item) = next(&items)? {
            let Ok(key) = label(&item, SIGDN_DESKTOPABSOLUTEPARSING) else {
                continue;
            };
            let key = key.to_ascii_lowercase();
            if key.contains(&format!("{PORTABLE:?}").to_ascii_lowercase()) {
                found.push(Phone {
                    id: Id::of(&item)?,
                    name: label(&item, SIGDN_NORMALDISPLAY)?,
                    usb: key.contains(r"\\?\usb#"),
                    key,
                });
            }
        }
    }
    Ok(found)
}

fn time(item: &IShellItem2) -> Option<SystemTime> {
    let time = unsafe { item.GetFileTime(&MODIFIED) }.ok()?;
    let ticks = u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime);
    let since_1970 = ticks.checked_sub(116_444_736_000_000_000)?;
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_nanos(since_1970.checked_mul(100)?))
}

/// The user may have told Windows to hide the endings of names.
fn name(item: &IShellItem2, folder: bool) -> Result<String> {
    let text = |key: &PROPERTYKEY| {
        unsafe { take_string(item.GetString(key)?)?.into_string() }
            .map_err(|_| Error::from_hresult(E_FAIL))
    };
    if let Some(name) = text(&FILE_NAME).ok().filter(|name| !name.is_empty()) {
        return Ok(name);
    }
    let mut name = label(&item.cast()?, SIGDN_NORMALDISPLAY)?;
    if !folder
        && !name.contains('.')
        && let Ok(ending) = text(&EXTENSION)
        && ending.starts_with('.')
    {
        name += &ending;
    }
    Ok(name)
}

/// What a folder has, or nothing when `go` said no.
pub fn read(folder: &Id, go: impl Fn() -> bool) -> Result<Option<Vec<Node>>> {
    let _sta = Apartment::enter()?;
    let items: IEnumShellItems = unsafe { folder.item()?.BindToHandler(None, &BHID_EnumItems)? };
    let mut found = Vec::new();
    while let Some(item) = next(&items)? {
        if !go() {
            return Ok(None);
        }
        let id = Id::of(&item)?;
        let item: IShellItem2 = item.cast()?;
        let kind = unsafe { item.GetAttributes(SFGAO_FOLDER | SFGAO_STREAM)? };
        // An archive is both.
        let folder = kind.contains(SFGAO_FOLDER) && !kind.contains(SFGAO_STREAM);
        found.push(Node {
            id,
            name: name(&item, folder)?,
            folder,
            size: unsafe { item.GetUInt64(&SIZE) }.ok().filter(|_| !folder),
            modified: time(&item),
        });
    }
    Ok(Some(found))
}

/// How many items a folder has.
pub fn count(folder: &Id, go: impl Fn() -> bool) -> Result<Option<usize>> {
    let _sta = Apartment::enter()?;
    let items: IEnumShellItems = unsafe { folder.item()?.BindToHandler(None, &BHID_EnumItems)? };
    let mut count = 0;
    while next(&items)?.is_some() {
        if !go() {
            return Ok(None);
        }
        count += 1;
    }
    Ok(Some(count))
}

/// The free and the whole space of a storage.
pub fn space(storage: &Id) -> Option<(u64, u64)> {
    let _sta = Apartment::enter().ok()?;
    let item = storage.item().ok()?;
    let [free, all] = [FREE, CAPACITY].map(|key| unsafe { item.GetUInt64(&key) });
    let (free, all) = (free.ok()?, all.ok()?);
    (all > 0 && free <= all).then_some((free, all))
}

/// Whether the device still answers. Its identity can be made without it.
pub fn present(device: &Id) -> bool {
    let first = || {
        let _sta = Apartment::enter()?;
        let items: IEnumShellItems =
            unsafe { device.item()?.BindToHandler(None, &BHID_EnumItems)? };
        next(&items)
    };
    matches!(first(), Ok(Some(_)))
}

/// The small picture that the device keeps for a file.
pub fn picture(file: &Id, edge: u32) -> Option<Bitmap> {
    let _sta = Apartment::enter().ok()?;
    let mut icon = Icon::from_item(
        &file.item().ok()?.cast().ok()?,
        edge.try_into().ok()?,
        SIIGBF_THUMBNAILONLY | SIIGBF_BIGGERSIZEOK,
    )?;
    let (width, height) = icon.size();
    let pixels = icon.pixels()?.iter().flat_map(|p| p.to_le_bytes());
    let pixels = pixels.collect();
    let (width, height) = (width as u32, height as u32);
    Some(Bitmap {
        source: (width, height),
        width,
        height,
        pixels,
    })
}

/// The contents of a file, for the thread that opened it.
pub struct Contents {
    stream: IStream,
    _sta: Apartment,
}

pub fn open(file: &Id) -> Result<Contents> {
    let _sta = Apartment::enter()?;
    let stream = unsafe { file.item()?.BindToHandler(None, &BHID_Stream)? };
    Ok(Contents { stream, _sta })
}

impl Read for Contents {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let size = buffer.len().try_into().unwrap_or(u32::MAX);
        let mut read = 0;
        unsafe {
            let result = self
                .stream
                .Read(buffer.as_mut_ptr().cast(), size, Some(&mut read));
            result.ok()?;
        }
        Ok(read as usize)
    }
}

type Told = Box<dyn Fn() + Send + Sync>;

/// Tells when a device of one kind comes or goes, from a thread of Windows.
pub struct Watch {
    handle: HCMNOTIFICATION,
    told: *mut Told,
}

impl Watch {
    pub fn new(kind: GUID, told: impl Fn() + Send + Sync + 'static) -> Result<Self> {
        let told: *mut Told = Box::into_raw(Box::new(Box::new(told)));
        let filter = CM_NOTIFY_FILTER {
            cbSize: size_of::<CM_NOTIFY_FILTER>() as u32,
            FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
            u: CM_NOTIFY_FILTER_0 {
                DeviceInterface: CM_NOTIFY_FILTER_0_0 { ClassGuid: kind },
            },
            ..Default::default()
        };
        let mut handle = HCMNOTIFICATION::default();
        let result = unsafe {
            CM_Register_Notification(&filter, Some(told.cast()), Some(changed), &mut handle)
        };
        if result != CR_SUCCESS {
            drop(unsafe { Box::from_raw(told) });
            return Err(Error::from_hresult(E_POINTER));
        }
        Ok(Self { handle, told })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            // Waits for a call that is still running.
            let _ = CM_Unregister_Notification(self.handle);
            drop(Box::from_raw(self.told));
        }
    }
}

unsafe extern "system" fn changed(
    _: HCMNOTIFICATION,
    context: *const std::ffi::c_void,
    action: CM_NOTIFY_ACTION,
    _: *const CM_NOTIFY_EVENT_DATA,
    _: u32,
) -> u32 {
    if matches!(
        action,
        CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL | CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL
    ) {
        unsafe { (*context.cast::<Told>())() };
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::archive::{Format, tests};

    /// Items of an archive have no path either, so they go the same way.
    #[test]
    fn items_without_a_path_are_listed_and_read() {
        let folder = tests::folder("phone");
        let path = folder.join("Phone.zip");
        let long = vec![7; 300_000];
        let all: [(&str, &[u8]); 3] = [
            ("DCIM/Camera/Фото 1.jpg", &long),
            ("DCIM/Camera/note", b"text"),
            ("DCIM/empty.txt", b""),
        ];
        tests::pack(&path, Format::Zip, None, &all);
        let _session = session().unwrap();
        let root = Id::of_path(&path);
        let level = |id: &Id| read(id, || true).unwrap().unwrap();
        let [dcim] = &level(&root)[..] else { panic!() };
        assert!(dcim.folder && dcim.name == "DCIM" && dcim.size.is_none());
        assert!(present(&root));
        assert_eq!(read(&dcim.id, || false).unwrap(), None);
        assert_eq!(count(&dcim.id, || true).unwrap(), Some(2));
        let inside = level(&dcim.id);
        let camera = inside.iter().find(|n| n.folder).unwrap();
        assert!(inside.iter().any(|n| !n.folder && n.name == "empty.txt"));
        let files = level(&camera.id);
        for (name, data) in [("Фото 1.jpg", &long[..]), ("note", b"text")] {
            let file = files.iter().find(|n| n.name == name).unwrap();
            assert_eq!(file.size, Some(data.len() as u64));
            assert!(file.modified.is_some());
            let mut found = Vec::new();
            open(&file.id).unwrap().read_to_end(&mut found).unwrap();
            assert!(found == data, "{name}");
        }
        // Here it is the space of the disk with the archive.
        assert!(space(&root).is_some_and(|(free, all)| 0 < free && free < all));
        assert_eq!(space(&dcim.id), None);
        std::fs::remove_file(&path).unwrap();
        assert!(!present(&root) && read(&dcim.id, || true).is_err());
        let _ = std::fs::remove_dir_all(folder);
    }

    /// Only counts, a name of a phone is private.
    #[test]
    #[ignore = "looks for real devices"]
    fn live_devices_are_found_and_watched() {
        let start = std::time::Instant::now();
        let found = phones().unwrap();
        println!("{} devices in {:?}", found.len(), start.elapsed());
        for phone in &found {
            let storages = read(&phone.id, || true).unwrap().unwrap();
            let spaces = storages.iter().filter_map(|s| space(&s.id)).count();
            println!("{} storages, {spaces} tell their space", storages.len());
        }
        drop(Watch::new(PORTABLE, || ()).unwrap());
        drop(Watch::new(VOLUME, || ()).unwrap());
    }
}
