//! Read-only requests. Version 1 carries a path. Version 2 additionally
//! binds a diagnostic request to one previously identified local file.
//! Version 3 uses the same checked payload for longer Explorer paths only.
//! Version 4 opens the page of one measurement and carries no path.
use super::*;
use new_win::start::paths::{Item, Query};
use std::os::windows::ffi::OsStrExt;

const CHECKED_VERSION: usize = 0x4e57_0002;
const LONG_CHECKED_VERSION: usize = 0x4e57_0003;
/// One number: which measurement to show.
const GRAPH_VERSION: usize = 0x4e57_0004;

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    Path(PathBuf),
    Checked(Item),
    Graph(Resource),
}

impl Request {
    pub fn checked(path: &Path, stamp: &str) -> Option<Self> {
        let item = Item::from_window_request(path, stamp)?;
        (!item.is_directory()).then_some(Self::Checked(item))
    }

    pub(super) fn path(&self) -> &Path {
        match self {
            Self::Path(path) => path,
            Self::Checked(item) => item.path(),
            Self::Graph(_) => Path::new(""),
        }
    }

    pub(super) fn encode(&self) -> (usize, Vec<u16>) {
        let mut data = Vec::new();
        let version = match self {
            Self::Path(_) => INSPECT_VERSION,
            Self::Graph(resource) => return (GRAPH_VERSION, vec![*resource as u16]),
            Self::Checked(item) => {
                data.extend(item.stamp().encode_utf16());
                if item.path().as_os_str().encode_wide().count() > Query::MAX_UNITS {
                    LONG_CHECKED_VERSION
                } else {
                    CHECKED_VERSION
                }
            }
        };
        data.extend(self.path().as_os_str().encode_wide());
        (version, data)
    }

    pub(super) fn accepts(version: usize, size: usize) -> bool {
        if !size.is_multiple_of(2) {
            return false;
        }
        match version {
            INSPECT_VERSION => (1..=32767).contains(&(size / 2)),
            CHECKED_VERSION => {
                (Item::STAMP_LEN + 3..=Item::STAMP_LEN + Query::MAX_UNITS).contains(&(size / 2))
            }
            LONG_CHECKED_VERSION => (Item::STAMP_LEN + Query::MAX_UNITS + 1
                ..=Item::STAMP_LEN + Item::WINDOW_PATH_UNITS)
                .contains(&(size / 2)),
            GRAPH_VERSION => size == 2,
            _ => false,
        }
    }

    pub(super) fn decode(version: usize, bytes: &[u8]) -> Option<Self> {
        if !Self::accepts(version, bytes.len()) {
            return None;
        }
        match version {
            INSPECT_VERSION => decode_path(bytes).map(Self::Path),
            GRAPH_VERSION => {
                let code = u16::from_le_bytes(bytes.try_into().ok()?);
                let all = Resource::ALL.into_iter();
                all.map(Self::Graph).nth(usize::from(code))
            }
            CHECKED_VERSION | LONG_CHECKED_VERSION => {
                let (header, path) = bytes.split_at_checked(2 * Item::STAMP_LEN)?;
                let mut stamp = [0; Item::STAMP_LEN];
                for (dest, pair) in stamp.iter_mut().zip(header.as_chunks::<2>().0) {
                    *dest = u8::try_from(u16::from_le_bytes(*pair)).ok()?;
                }
                Self::checked(&decode_path(path)?, std::str::from_utf8(&stamp).ok()?)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_checked_paths_have_a_separate_bounded_payload() {
        let stamp = format!("f{:048x}", 9);
        let mut file = PathBuf::from(r"C:\Folder");
        for _ in 0..5 {
            file.push("Дані😀".repeat(30));
        }
        file.push("file.txt");
        assert!(Item::from_request(&file, &stamp).is_none());
        let request = Request::checked(&file, &stamp).unwrap();
        let (version, data) = request.encode();
        assert_eq!(version, LONG_CHECKED_VERSION);
        let bytes: Vec<_> = data.into_iter().flat_map(u16::to_le_bytes).collect();
        assert_eq!(Request::decode(version, &bytes), Some(request));
        assert!(Request::decode(CHECKED_VERSION, &bytes).is_none());
        assert!(Request::decode(INSPECT_VERSION, &bytes).is_none());
        assert!(!Request::accepts(
            version,
            2 * (Item::STAMP_LEN + Query::MAX_UNITS)
        ));
        assert!(Request::accepts(
            version,
            2 * (Item::STAMP_LEN + Item::WINDOW_PATH_UNITS)
        ));
        assert!(!Request::accepts(
            version,
            2 * (Item::STAMP_LEN + Item::WINDOW_PATH_UNITS + 1)
        ));
        assert!(Request::decode(version, &bytes[..bytes.len() - 1]).is_none());
        assert!(Request::checked(&file, &stamp.replacen('f', "d", 1)).is_none());
        for name in ["..", "NUL", "a:stream", "file."] {
            assert!(Request::checked(&file.with_file_name(name), &stamp).is_none());
        }
    }

    #[test]
    fn both_protocol_versions_roundtrip_but_cannot_substitute_for_one_another() {
        let exe = std::env::current_exe().unwrap();
        let item = Query::parse(exe.to_str().unwrap())
            .unwrap()
            .unwrap()
            .resolve()
            .unwrap();
        let encode = |request: &Request| {
            let (version, words) = request.encode();
            (
                version,
                words
                    .into_iter()
                    .flat_map(u16::to_le_bytes)
                    .collect::<Vec<_>>(),
            )
        };
        let legacy = Request::Path(exe.clone());
        let graph = Request::Graph(Resource::Graphics);
        let (v4, page) = encode(&graph);
        assert_eq!(Request::decode(v4, &page), Some(graph));
        assert!(Request::decode(v4, &[9, 0]).is_none());
        assert!(Request::decode(v4, &[1]).is_none());
        let checked = Request::Checked(item);
        let (v1, old) = encode(&legacy);
        let (v2, mut data) = encode(&checked);
        assert_eq!(Request::decode(v1, &old), Some(legacy));
        assert_eq!(Request::decode(v2, &data), Some(checked));
        assert!(Request::decode(v1, &data).is_none());
        assert!(Request::decode(v2, &old).is_none());
        assert!(Request::decode(v2 + 1, &data).is_none());
        assert!(Request::decode(v2, &vec![1; 2 * (Item::STAMP_LEN + 513)]).is_none());
        for len in 0..=2 * Item::STAMP_LEN {
            assert!(Request::decode(v2, &data[..len]).is_none());
        }
        assert!(Request::decode(v2, &data[..data.len() - 1]).is_none());
        data[0] = b'd';
        assert!(Request::decode(v2, &data).is_none());
        data[0] = b'f';
        data[1] = 1;
        assert!(Request::decode(v2, &data).is_none());
        data[1] = 0;
        data.extend([0, 0]);
        assert!(Request::decode(v2, &data).is_none());
    }
}
