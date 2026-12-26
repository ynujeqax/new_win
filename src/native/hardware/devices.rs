//! Installed devices with their drivers, from the configuration manager of
//! Windows. The identifiers of the devices only lead to their values, they can
//! hold a serial number and never leave this file.
use crate::{native::machine, taskbar::calendar::Date};
use std::fs::File;
use windows::{
    Win32::{
        Devices::{DeviceAndDriverInstallation::*, Properties::*},
        Foundation::{DEVPROPKEY, FILETIME, SYSTEMTIME},
        NetworkManagement::WiFi::{
            DEVPKEY_PciDevice_CurrentLinkSpeed, DEVPKEY_PciDevice_CurrentLinkWidth,
            DEVPKEY_PciDevice_MaxLinkSpeed, DEVPKEY_PciDevice_MaxLinkWidth,
        },
        System::Time::FileTimeToSystemTime,
    },
    core::{GUID, HSTRING, PCWSTR},
};

/// The lanes of PCI Express between a device and the board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    pub generation: u32,
    pub lanes: u32,
    /// What the device itself can do.
    pub most: Option<(u32, u32)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Driver {
    pub version: Option<String>,
    pub date: Option<Date>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub name: String,
    /// What it is plugged into: "PCI", "USB". Windows makes others itself.
    pub bus: String,
    /// Of a card on PCI Express.
    pub link: Option<Link>,
    pub driver: Driver,
}

struct Node(u32);

/// Strings one after another, the last one is empty.
fn words(list: &[u16]) -> Vec<String> {
    let parts = list.split(|c| *c == 0).filter(|part| !part.is_empty());
    parts.map(String::from_utf16_lossy).collect()
}

impl Node {
    fn find(id: &str) -> Option<Self> {
        let mut node = 0;
        let id = HSTRING::from(id);
        let found = unsafe { CM_Locate_DevNodeW(&mut node, &id, CM_LOCATE_DEVNODE_NORMAL) };
        (found == CR_SUCCESS).then_some(Self(node))
    }

    fn parent(&self) -> Option<Self> {
        let mut node = 0;
        let found = unsafe { CM_Get_Parent(&mut node, self.0, 0) };
        (found == CR_SUCCESS).then_some(Self(node))
    }

    /// The bytes of a value that has the expected type.
    fn value(&self, key: &DEVPROPKEY, wanted: DEVPROPTYPE) -> Option<Vec<u8>> {
        let mut kind = DEVPROPTYPE::default();
        let mut data = vec![0u8; 1024];
        let mut size = data.len() as u32;
        let into = Some(data.as_mut_ptr());
        let code = unsafe { CM_Get_DevNode_PropertyW(self.0, key, &mut kind, into, &mut size, 0) };
        data.truncate(size as usize);
        (code == CR_SUCCESS && kind == wanted).then_some(data)
    }

    fn text(&self, key: &DEVPROPKEY) -> Option<String> {
        let data = self.value(key, DEVPROP_TYPE_STRING)?;
        let letters = data.as_chunks().0.iter().map(|c| u16::from_le_bytes(*c));
        words(&letters.collect::<Vec<_>>()).into_iter().next()
    }

    fn number(&self, key: &DEVPROPKEY) -> Option<u32> {
        let data = self.value(key, DEVPROP_TYPE_UINT32)?;
        Some(u32::from_le_bytes(data.try_into().ok()?))
    }

    fn date(&self, key: &DEVPROPKEY) -> Option<Date> {
        let data = self.value(key, DEVPROP_TYPE_FILETIME)?;
        let ticks = u64::from_le_bytes(data.try_into().ok()?);
        let time = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let mut day = SYSTEMTIME::default();
        unsafe { FileTimeToSystemTime(&time, &mut day) }.ok()?;
        Date::new(day.wYear, day.wMonth, day.wDay)
    }

    fn link(&self) -> Option<Link> {
        let pair = |speed, width| {
            let pair = self.number(speed).zip(self.number(width));
            pair.filter(|&(speed, width)| speed > 0 && width > 0)
        };
        let (generation, lanes) = pair(
            &DEVPKEY_PciDevice_CurrentLinkSpeed,
            &DEVPKEY_PciDevice_CurrentLinkWidth,
        )?;
        Some(Link {
            generation,
            lanes,
            most: pair(
                &DEVPKEY_PciDevice_MaxLinkSpeed,
                &DEVPKEY_PciDevice_MaxLinkWidth,
            ),
        })
    }

    fn installed(&self) -> Option<Installed> {
        Some(Installed {
            name: self
                .text(&DEVPKEY_Device_FriendlyName)
                .or_else(|| self.text(&DEVPKEY_Device_DeviceDesc))?,
            bus: self
                .text(&DEVPKEY_Device_EnumeratorName)
                .unwrap_or_default(),
            link: self.link(),
            driver: Driver {
                version: self
                    .marketed()
                    .or_else(|| self.text(&DEVPKEY_Device_DriverVersion)),
                date: self.date(&DEVPKEY_Device_DriverDate),
            },
        })
    }

    /// AMD writes the version that people know beside the one of the file.
    fn marketed(&self) -> Option<String> {
        const CLASSES: &str = r"SYSTEM\CurrentControlSet\Control\Class";
        let key = self.text(&DEVPKEY_Device_Driver)?;
        machine::text(&format!(r"{CLASSES}\{key}"), "RadeonSoftwareVersion")
    }
}

/// The devices of one class that are present now.
pub fn of_class(class: GUID) -> Vec<Installed> {
    let class = HSTRING::from(format!("{{{class:?}}}"));
    let flags = CM_GETIDLIST_FILTER_CLASS | CM_GETIDLIST_FILTER_PRESENT;
    let mut size = 0;
    let mut list = Vec::new();
    // A device can arrive between the two questions.
    for _ in 0..3 {
        if unsafe { CM_Get_Device_ID_List_SizeW(&mut size, &class, flags) } != CR_SUCCESS {
            return Vec::new();
        }
        list = vec![0; size as usize + 1];
        match unsafe { CM_Get_Device_ID_ListW(&class, &mut list, flags) } {
            CR_SUCCESS => break,
            CR_BUFFER_SMALL => list.clear(),
            _ => return Vec::new(),
        }
    }
    let ids = words(&list);
    ids.iter()
        .filter_map(|id| Node::find(id)?.installed())
        .collect()
}

/// The path of every disk, by which it can be opened.
pub(super) fn disk_paths() -> Vec<String> {
    use windows::Win32::System::Ioctl::GUID_DEVINTERFACE_DISK;
    let kind = GUID_DEVINTERFACE_DISK;
    let present = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
    let mut size = 0;
    let asked =
        unsafe { CM_Get_Device_Interface_List_SizeW(&mut size, &kind, PCWSTR::null(), present) };
    let mut list = vec![0; size as usize + 1];
    if asked != CR_SUCCESS
        || unsafe { CM_Get_Device_Interface_ListW(&kind, PCWSTR::null(), &mut list, present) }
            != CR_SUCCESS
    {
        return Vec::new();
    }
    words(&list)
}

/// The lanes of every disk that is a card on PCI Express, by its number.
pub(super) fn disk_links(number: impl Fn(&File) -> Option<u32>) -> Vec<(u32, Link)> {
    let link = |path: &String| {
        let file = super::device(path).ok()?;
        // The disk stands below the controller, which is the card.
        let card = Node::find(&instance(path)?)?.parent()?;
        Some((number(&file)?, card.link()?))
    };
    disk_paths().iter().filter_map(link).collect()
}

/// "\\?\SCSI#Disk&Ven#5&1#{class}" belongs to the device "SCSI\Disk&Ven\5&1".
pub(super) fn instance(path: &str) -> Option<String> {
    let (id, _) = path.strip_prefix(r"\\?\")?.rsplit_once('#')?;
    Some(id.replace('#', r"\"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_of_an_interface_names_its_device() {
        let path = r"\\?\DISPLAY#ABC1234#5&1a2b#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
        assert_eq!(instance(path).as_deref(), Some(r"DISPLAY\ABC1234\5&1a2b"));
        assert_eq!(instance("C:"), None);
        assert_eq!(words(&[65, 0, 66, 66, 0, 0]), ["A", "BB"]);
    }

    #[test]
    fn every_present_display_adapter_has_a_name_and_a_driver() {
        for device in of_class(GUID_DEVCLASS_DISPLAY) {
            assert!(!device.name.is_empty());
            assert!(device.driver.version.is_some(), "{}", device.name);
        }
        assert!(of_class(GUID::zeroed()).is_empty());
    }
}
