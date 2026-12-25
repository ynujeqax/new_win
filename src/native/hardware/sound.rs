//! The devices that play sound, with the format that Windows sends to them. No
//! stream is opened.
use super::devices::{self, Driver};
use crate::native::shell::Apartment;
use windows::Win32::{
    Devices::{
        DeviceAndDriverInstallation::GUID_DEVCLASS_MEDIA,
        FunctionDiscovery::{PKEY_Device_DeviceDesc, PKEY_DeviceInterface_FriendlyName},
    },
    Foundation::PROPERTYKEY,
    Media::Audio::*,
    System::{
        Com::{StructuredStorage::*, *},
        Variant::VT_BLOB,
    },
    UI::Shell::PropertiesSystem::IPropertyStore,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sound {
    /// The device, which can have several outputs.
    pub name: String,
    /// The output that plays now, or else the first one: "Speakers".
    pub output: Option<String>,
    /// Windows plays everything here unless told otherwise.
    pub usual: bool,
    pub format: Option<Format>,
    pub driver: Driver,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub hertz: u32,
    pub bits: u16,
    pub channels: u16,
}

fn text(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    unsafe {
        let mut value = store.GetValue(key).ok()?;
        let text = PropVariantToStringAlloc(&value);
        let _ = PropVariantClear(&mut value);
        let text = text.ok()?;
        let copy = text.to_string().ok();
        CoTaskMemFree(Some(text.0.cast()));
        copy.filter(|text| !text.is_empty())
    }
}

/// Windows numbers devices of one name, and outputs of one card: "2- USB Audio",
/// "1 - Display". The number says nothing to people.
fn unnumbered(name: &str) -> &str {
    let rest = name.trim_start_matches(|c: char| c.is_ascii_digit());
    let own = rest.trim_start().strip_prefix("- ");
    own.filter(|_| rest.len() < name.len()).unwrap_or(name)
}

/// The tag of a format that is described after its first part.
const EXTENSIBLE: u16 = 0xfffe;

/// The start of WAVEFORMATEX. A longer one can have fewer bits than its samples
/// take, and names them after it.
fn format(data: &[u8]) -> Option<Format> {
    let word = |at: usize| Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?));
    let extended = word(0)? == EXTENSIBLE;
    let bits = word(14)?;
    Some(Format {
        channels: word(2)?,
        hertz: u32::from(word(6)?) << 16 | u32::from(word(4)?),
        bits: word(18)
            .filter(|&n| extended && n > 0 && n <= bits)
            .unwrap_or(bits),
    })
    .filter(|f| f.hertz > 0 && f.bits > 0 && f.channels > 0)
}

fn stored_format(store: &IPropertyStore) -> Option<Format> {
    unsafe {
        let mut value = store.GetValue(&PKEY_AudioEngine_DeviceFormat).ok()?;
        let inner = &value.Anonymous.Anonymous;
        let blob = (inner.vt == VT_BLOB).then(|| inner.Anonymous.blob);
        // An empty one can have no address, and a slice needs one.
        let found = blob.filter(|blob| !blob.pBlobData.is_null()).map(|blob| {
            let data = std::slice::from_raw_parts(blob.pBlobData, blob.cbSize as usize);
            format(data)
        });
        let _ = PropVariantClear(&mut value);
        found.flatten()
    }
}

fn outputs() -> windows::core::Result<Vec<Sound>> {
    let _apartment = Apartment::enter()?;
    let mut found: Vec<Sound> = Vec::new();
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let id = |device: &IMMDevice| {
            let id = device.GetId().ok()?;
            let text = id.to_string().ok();
            CoTaskMemFree(Some(id.0.cast()));
            text
        };
        let usual = all.GetDefaultAudioEndpoint(eRender, eMultimedia).ok();
        let usual = usual.as_ref().and_then(id);
        let list = all.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for n in 0..list.GetCount()? {
            let Ok(device) = list.Item(n) else {
                continue;
            };
            // One that has just been unplugged does not hide the others.
            let Ok(store) = device.OpenPropertyStore(STGM_READ) else {
                continue;
            };
            let Some(name) = text(&store, &PKEY_DeviceInterface_FriendlyName) else {
                continue;
            };
            let next = Sound {
                usual: usual.is_some() && id(&device) == usual,
                name,
                output: text(&store, &PKEY_Device_DeviceDesc).map(|name| unnumbered(&name).into()),
                format: stored_format(&store),
                driver: Driver::default(),
            };
            match found.iter_mut().find(|sound| sound.name == next.name) {
                Some(known) if next.usual => *known = next,
                Some(_) => {}
                None => found.push(next),
            }
        }
    }
    Ok(found)
}

pub fn sounds() -> Vec<Sound> {
    let mut found = outputs().unwrap_or_default();
    if !found.is_empty() {
        let devices = devices::of_class(GUID_DEVCLASS_MEDIA);
        for sound in &mut found {
            sound.name = unnumbered(&sound.name).into();
            if let Some(device) = devices.iter().find(|d| d.name == sound.name) {
                sound.driver = device.driver.clone();
            }
        }
    }
    // What plays now comes first.
    found.sort_by_key(|sound| !sound.usual);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_format_names_the_bits_that_are_used() {
        let mut data = vec![0u8; 40];
        data[..2].copy_from_slice(&EXTENSIBLE.to_le_bytes());
        data[2] = 2;
        data[4..8].copy_from_slice(&48_000u32.to_le_bytes());
        data[14] = 32;
        data[18] = 24;
        let found = format(&data).unwrap();
        assert_eq!((found.hertz, found.bits, found.channels), (48_000, 24, 2));
        data[18] = 0;
        assert_eq!(format(&data).unwrap().bits, 32);
        assert_eq!(format(&data[..15]), None);
        assert_eq!(format(&[0; 40]), None);
    }

    #[test]
    fn a_number_before_a_name_is_left_out_and_a_name_with_one_stays() {
        assert_eq!(unnumbered("2- USB Audio"), "USB Audio");
        assert_eq!(unnumbered("1 - GO27Q24G"), "GO27Q24G");
        for name in ["27 inch", "- Audio", "USB - 2", "3"] {
            assert_eq!(unnumbered(name), name);
        }
    }

    #[test]
    fn at_most_one_device_plays_by_itself() {
        let found = sounds();
        assert!(found.iter().filter(|sound| sound.usual).count() <= 1);
        assert!(found.iter().all(|sound| !sound.name.is_empty()));
    }
}
