//! Paired Bluetooth devices.
use std::collections::BTreeMap;
use windows::{
    Devices::{
        Bluetooth::{
            BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice, BluetoothMajorClass,
        },
        Enumeration::{DeviceInformation, DeviceInformationKind, DeviceUnpairingResultStatus},
    },
    Foundation::IReference,
    Win32::Foundation::E_FAIL,
    core::{GUID, HSTRING, Interface, Result},
};
use windows_collections::IIterable;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Audio,
    Mouse,
    Keyboard,
    Phone,
    Computer,
    #[default]
    Other,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Device {
    /// A device with both radio types has two.
    ids: Vec<String>,
    pub address: String,
    pub name: String,
    pub kind: Kind,
    pub connected: bool,
    /// Percent, if the device tells it.
    pub charge: Option<u8>,
}

const CONTAINER: &str = "System.Devices.Aep.ContainerId";
/// DEVPKEY_Bluetooth_Battery, which the drivers of Windows fill.
const CHARGE: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2";

fn wanted(name: &str) -> IIterable<HSTRING> {
    vec![HSTRING::from(name)].into()
}

fn classic(id: &HSTRING) -> Result<(Kind, bool)> {
    let device = BluetoothDevice::FromIdAsync(id)?.join()?;
    let class = device.ClassOfDevice()?;
    let minor = class.MinorClass()?;
    let kind = match class.MajorClass()? {
        BluetoothMajorClass::AudioVideo => Kind::Audio,
        BluetoothMajorClass::Phone => Kind::Phone,
        BluetoothMajorClass::Computer => Kind::Computer,
        // The bits of the Bluetooth class list: 16 for keys, 32 for a pointer.
        BluetoothMajorClass::Peripheral if minor.0 & 16 != 0 => Kind::Keyboard,
        BluetoothMajorClass::Peripheral if minor.0 & 32 != 0 => Kind::Mouse,
        _ => Kind::Other,
    };
    let connected = device.ConnectionStatus()? == BluetoothConnectionStatus::Connected;
    Ok((kind, connected))
}

/// Numbers of the Bluetooth appearance list.
fn appearance(category: u16, part: u16) -> Kind {
    match (category, part) {
        (1, _) => Kind::Phone,
        (2, _) => Kind::Computer,
        (15, 1) => Kind::Keyboard,
        (15, 2) => Kind::Mouse,
        (33 | 34 | 37, _) => Kind::Audio,
        _ => Kind::Other,
    }
}

fn low_energy(id: &HSTRING) -> Result<(Kind, bool)> {
    let device = BluetoothLEDevice::FromIdAsync(id)?.join()?;
    let look = device.Appearance()?;
    let kind = appearance(look.Category()?, look.SubCategory()?);
    let connected = device.ConnectionStatus()? == BluetoothConnectionStatus::Connected;
    Ok((kind, connected))
}

fn charge(container: GUID) -> Result<Option<u8>> {
    let query = format!("System.Devices.ContainerId:=\"{{{container:?}}}\"");
    let kind = DeviceInformationKind::Device;
    let parts = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
        &HSTRING::from(query),
        &wanted(CHARGE),
        kind,
    )?
    .join()?;
    let value = |part: DeviceInformation| {
        let value = part
            .Properties()
            .ok()?
            .Lookup(&HSTRING::from(CHARGE))
            .ok()?;
        value.cast::<IReference<u8>>().ok()?.Value().ok()
    };
    Ok(parts.into_iter().filter_map(value).find(|v| *v <= 100))
}

/// A device with both radio types answers twice under one address.
fn merge(all: Vec<Device>) -> Vec<Device> {
    let mut found = BTreeMap::<String, Device>::new();
    for next in all {
        let Some(old) = found.get_mut(&next.address) else {
            found.insert(next.address.clone(), next);
            continue;
        };
        old.ids.extend(next.ids);
        old.kind = old.kind.min(next.kind);
        old.connected |= next.connected;
        old.charge = old.charge.or(next.charge);
        if old.name.is_empty() {
            old.name = next.name;
        }
    }
    let mut found: Vec<_> = found.into_values().collect();
    found.sort_by_key(|d| (d.name.to_lowercase(), d.address.clone()));
    // Two equal names need something to tell them apart.
    let names: Vec<_> = found.iter().map(|d| d.name.clone()).collect();
    for device in &mut found {
        if names.iter().filter(|n| **n == device.name).count() > 1 {
            let end = device.address.len().saturating_sub(5);
            let tail = device.address.get(end..).unwrap_or_default().to_uppercase();
            device.name = format!("{} · {tail}", device.name)
                .trim_start_matches(" · ")
                .into();
        }
    }
    found
}

/// Paired devices. The state of each is read again on every call.
pub fn devices() -> Result<Vec<Device>> {
    if cfg!(feature = "test-profile") && std::env::var_os("NEW_WIN_TEST_WIFI").is_some() {
        return Ok(vec![
            sample("Studio headphones", Kind::Audio, Some(86), true),
            sample("MX Master", Kind::Mouse, None, true),
            sample("Keyboard", Kind::Keyboard, None, false),
            sample(
                "A phone with a name too long for one line",
                Kind::Phone,
                None,
                false,
            ),
        ]);
    }
    let mut all = Vec::new();
    for (query, low) in [
        (
            BluetoothDevice::GetDeviceSelectorFromPairingState(true)?,
            false,
        ),
        (
            BluetoothLEDevice::GetDeviceSelectorFromPairingState(true)?,
            true,
        ),
    ] {
        let list = DeviceInformation::FindAllAsyncAqsFilterAndAdditionalProperties(
            &query,
            &wanted(CONTAINER),
        )?
        .join()?;
        for device in list {
            let id = device.Id()?;
            // A device that does not answer is still paired.
            let state = if low { low_energy(&id) } else { classic(&id) };
            let (kind, connected) = state.unwrap_or_default();
            let container = || {
                let value = device.Properties()?.Lookup(&HSTRING::from(CONTAINER))?;
                value.cast::<IReference<GUID>>()?.Value()
            };
            let level = connected
                .then(|| container().and_then(charge).ok().flatten())
                .flatten();
            let id = id.to_string_lossy();
            all.push(Device {
                address: id.rsplit('-').next().unwrap_or(&id).to_owned(),
                name: device.Name()?.to_string_lossy(),
                ids: vec![id],
                kind,
                connected,
                charge: level,
            });
        }
    }
    Ok(merge(all))
}

/// Windows forgets the device. It must be paired again to return.
pub fn remove(device: &Device) -> Result<()> {
    if cfg!(any(test, feature = "test-profile")) {
        return Err(windows::Win32::Foundation::E_NOTIMPL.into());
    }
    for id in &device.ids {
        let info = DeviceInformation::CreateFromIdAsync(&HSTRING::from(id))?.join()?;
        let status = info.Pairing()?.UnpairAsync()?.join()?.Status()?;
        let done = [
            DeviceUnpairingResultStatus::Unpaired,
            DeviceUnpairingResultStatus::AlreadyUnpaired,
        ];
        if !done.contains(&status) {
            return Err(E_FAIL.into());
        }
    }
    Ok(())
}

/// A made-up device for tests.
#[doc(hidden)]
pub fn sample(name: &str, kind: Kind, charge: Option<u8>, connected: bool) -> Device {
    Device {
        ids: Vec::new(),
        address: name.into(),
        name: name.into(),
        kind,
        connected,
        charge,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_radio_types_are_one_device_and_equal_names_differ() {
        let device = |address: &str, name: &str, kind, connected, charge| Device {
            ids: vec![format!("x-{address}")],
            address: address.into(),
            name: name.into(),
            kind,
            connected,
            charge,
        };
        let list = merge(vec![
            device("00:11:22:33:44:5f", "Buds", Kind::Audio, false, None),
            device("00:11:22:33:44:5f", "Buds", Kind::Other, true, Some(80)),
            device("00:11:22:33:44:60", "Mouse", Kind::Mouse, false, None),
            device("00:11:22:33:44:61", "mouse", Kind::Mouse, false, None),
            device("00:11:22:33:44:62", "Mouse", Kind::Mouse, true, None),
        ]);
        assert_eq!(list.len(), 4);
        assert_eq!((list[0].kind, list[0].connected), (Kind::Audio, true));
        assert_eq!((list[0].charge, list[0].ids.len()), (Some(80), 2));
        let names: Vec<_> = list.iter().map(|d| &d.name[..]).collect();
        assert_eq!(names, ["Buds", "Mouse · 44:60", "mouse", "Mouse · 44:62"]);
    }

    #[test]
    fn windows_accepts_the_questions() {
        devices().unwrap();
        // No device has this container, but Windows has to know the property.
        assert_eq!(charge(GUID::from_u128(7)), Ok(None));
        assert_eq!(appearance(15, 2), Kind::Mouse);
    }
}
