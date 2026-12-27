//! The title, artist and album that a sound carries.
use super::*;
use windows::{
    Win32::{
        Foundation::PROPERTYKEY,
        System::Com::{
            CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IStream, STGM_READ,
            StructuredStorage::{PropVariantClear, PropVariantToStringAlloc},
        },
        System::Variant::VT_STREAM,
        UI::Shell::PropertiesSystem::{IInitializeWithStream, IPropertyStore},
    },
    core::{GUID, Interface},
};
const MUSIC: GUID = GUID::from_u128(0x56a3372e_ce9c_11d2_9f0e_006097c686f6);
const TITLE: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9),
    pid: 2,
};
const ARTIST: PROPERTYKEY = PROPERTYKEY {
    fmtid: MUSIC,
    pid: 2,
};
const ALBUM: PROPERTYKEY = PROPERTYKEY {
    fmtid: MUSIC,
    pid: 4,
};
const PICTURE: PROPERTYKEY = PROPERTYKEY {
    fmtid: TITLE.fmtid,
    pid: 27,
};
/// Longer texts are not names.
const LONGEST: usize = 200;
/// A larger picture of an album is not worth the wait.
const HEAVIEST: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
}

/// One line, or nothing. The file may hold any text.
fn tidy(text: &str) -> Option<String> {
    let line: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(LONGEST)
        .collect();
    let line = line.trim();
    (!line.is_empty()).then(|| line.to_owned())
}

/// Windows names every artist of a FLAC file twice.
pub(super) fn each_once(artists: &str) -> String {
    let mut seen = Vec::new();
    for artist in artists.split("; ") {
        if !seen.contains(&artist) {
            seen.push(artist);
        }
    }
    seen.join("; ")
}

/// The readers that Windows itself has. The registry could name a foreign one,
/// which would then run inside this program.
fn reader(mime: &str) -> Option<GUID> {
    Some(GUID::from_u128(match mime {
        "audio/mpeg" => 0xc120de80_fde4_49f5_a713_e902ef062b8a,
        "audio/mp4" => 0xf81b1b56_7613_4ee4_bc05_1fab5de5c07e,
        "audio/aac" => 0x80009818_f38f_4af1_87b5_eadab9433e58,
        "audio/flac" => 0xc10e23a2_bff0_4113_bce8_c91be754e281,
        "audio/wav" => 0xe46787a1_4629_4423_a693_be1f003b2742,
        "audio/x-ms-wma" => 0xaeb16279_b750_48f1_8586_97956060175a,
        "audio/ogg" => 0x487ba7b8_4db0_465f_b122_c74a445a095d,
        _ => return None,
    }))
}

/// A file of a picture, as long as it is not too large.
fn whole(stream: &IStream) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut part = vec![0; 256 * 1024];
    loop {
        let mut read = 0;
        let len = part.len() as u32;
        unsafe { stream.Read(part.as_mut_ptr().cast(), len, Some(&mut read)) }.ok()?;
        let Some(part) = part.get(..read as usize).filter(|p| !p.is_empty()) else {
            return Ok(out);
        };
        if out.len() + part.len() > HEAVIEST {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        out.extend(part);
    }
}

/// The names, and the file of the picture of the album or nothing. COM has to
/// be started.
pub(super) fn read(file: &File, mime: &str) -> io::Result<(Tags, Vec<u8>)> {
    let reader = reader(mime).ok_or_else(refused)?;
    unsafe {
        let start: IInitializeWithStream = CoCreateInstance(&reader, None, CLSCTX_INPROC_SERVER)?;
        start.Initialize(&stream::plain(file)?, STGM_READ.0)?;
        let store: IPropertyStore = start.cast()?;
        let text = |key: &PROPERTYKEY| {
            let mut value = store.GetValue(key).ok()?;
            let text = PropVariantToStringAlloc(&value).ok();
            let _ = PropVariantClear(&mut value);
            let text = text?;
            let line = tidy(&text.to_string().unwrap_or_default());
            CoTaskMemFree(Some(text.0.cast()));
            line
        };
        let picture = store.GetValue(&PICTURE).ok().and_then(|mut value| {
            let inner = &value.Anonymous.Anonymous;
            let stream = match inner.vt {
                VT_STREAM => (*inner.Anonymous.pStream).clone(),
                _ => None,
            };
            let picture = stream.and_then(|s| whole(&s).ok());
            let _ = PropVariantClear(&mut value);
            picture
        });
        let tags = Tags {
            title: text(&TITLE),
            artist: text(&ARTIST).as_deref().map(each_once),
            album: text(&ALBUM),
        };
        Ok((tags, picture.unwrap_or_default()))
    }
}
