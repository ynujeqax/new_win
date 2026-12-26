//! What a program says about itself in its version resource.
use std::{ffi::c_void, path::Path};
use windows::{
    Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
    core::HSTRING,
};

/// A resource can be larger, but then it is not a usual program.
const LIMIT: u32 = 1 << 20;
const LONGEST: usize = 80;

struct Block(Vec<u16>);

impl Block {
    fn read(path: &Path) -> Option<Self> {
        let path = super::local::long(path);
        let size = unsafe { GetFileVersionInfoSizeW(&path, None) };
        if size == 0 || size > LIMIT {
            return None;
        }
        let mut data = vec![0u16; (size as usize).div_ceil(2)];
        unsafe { GetFileVersionInfoW(&path, None, size, data.as_mut_ptr().cast()) }.ok()?;
        Some(Self(data))
    }

    /// Text values count characters and the translation table counts bytes.
    /// Both start at an even address inside the block.
    fn value(&self, key: &str, bytes: bool) -> Option<&[u16]> {
        let mut start: *mut c_void = std::ptr::null_mut();
        let mut length = 0;
        let found = unsafe {
            VerQueryValueW(
                self.0.as_ptr().cast(),
                &HSTRING::from(key),
                &mut start,
                &mut length,
            )
        };
        if !found.as_bool() {
            return None;
        }
        // A damaged file must not lead outside of the block.
        let offset = (start as usize).checked_sub(self.0.as_ptr() as usize)?;
        let count = length as usize / if bytes { 2 } else { 1 };
        if offset % 2 != 0 {
            return None;
        }
        self.0.get(offset / 2..(offset / 2).checked_add(count)?)
    }
}

fn clean(text: &[u16]) -> Option<String> {
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    let text: String = String::from_utf16_lossy(&text[..end])
        .chars()
        // Direction marks could make a name read as another one.
        .filter(|c| !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        .filter(|c| !c.is_control())
        .take(LONGEST)
        .collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// Reads the file, so call it on a worker thread.
pub fn program_name(path: &Path) -> Option<String> {
    describe(path).name
}

#[derive(Default)]
pub struct Description {
    pub name: Option<String>,
    /// As the file claims. Only a signature could prove it.
    pub company: Option<String>,
}

/// Reads the file, so call it on a worker thread.
pub fn describe(path: &Path) -> Description {
    let Some(block) = Block::read(path) else {
        return Description::default();
    };
    let listed = block
        .value(r"\VarFileInfo\Translation", true)
        .and_then(|pairs| pairs.first_chunk::<2>())
        .map(|&[language, page]| (language, page));
    let text = |field: &str| {
        listed
            .into_iter()
            .chain([(0x409, 1200), (0x409, 1252), (0, 1200)])
            .find_map(|(language, page)| {
                let key = format!(r"\StringFileInfo\{language:04x}{page:04x}\{field}");
                clean(block.value(&key, false)?)
            })
    };
    Description {
        name: text("FileDescription"),
        company: text("CompanyName"),
    }
}

/// The version of the file as four numbers.
pub fn number(path: &Path) -> Option<String> {
    let block = Block::read(path)?;
    // VS_FIXEDFILEINFO, read in halves. The low half of a number comes first.
    let fixed = block.value(r"\", true)?;
    match fixed.first_chunk::<8>()? {
        [0x04bd, 0xfeef, _, _, b, a, d, c] => Some(format!("{a}.{b}.{c}.{d}")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_lose_padding_and_control_characters() {
        let wide = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        assert_eq!(
            clean(&wide(" Note\u{7}\u{202e}pad \0rest")),
            Some("Notepad".into())
        );
        assert_eq!(clean(&wide("  \0")), None);
        assert_eq!(clean(&wide(&"n".repeat(500))).unwrap().len(), LONGEST);
        assert_eq!(program_name(Path::new(r"C:\no such file.exe")), None);
    }

    #[test]
    fn a_windows_program_has_a_name() {
        let system = std::env::var_os("SystemRoot").unwrap();
        let path = Path::new(&system).join(r"System32\cmd.exe");
        assert!(program_name(&path).is_some_and(|name| !name.ends_with(".exe")));
        assert!(describe(&path).company.unwrap().contains("Microsoft"));

        // Longer than the function of Windows takes without a prefix.
        let root = std::env::temp_dir().join(format!("nw-version-{}", std::process::id()));
        let far = root.join("a".repeat(150)).join("b".repeat(150));
        std::fs::create_dir_all(&far).unwrap();
        std::fs::copy(&path, far.join("cmd.exe")).unwrap();
        assert_eq!(program_name(&far.join("cmd.exe")), program_name(&path));
        std::fs::remove_dir_all(root).unwrap();
    }
}
