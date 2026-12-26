//! A tab is navigation state, never a remote listing, shell verb or file operation.
//! Only current folders are read. History and unfinished edits are inert data.
use super::labels::Label;
use super::split::Splits;
use super::*;
use std::{
    collections::HashSet,
    ffi::OsStr,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Component, Prefix},
};

pub const MAX_BYTES: usize = 2 * 1024 * 1024;
const VERSION: &[u8] = b"NWT\x01";
const SIZED_VERSION: &[u8] = b"NWT\x02";
// Tagged visits can include Home, which carries no path, identity or listing.
const PAGE_VERSION: &[u8] = b"NWT\x03";
// Keep v3 strict. Only frames containing Favorites need the new tag.
const FAVORITES_VERSION: &[u8] = b"NWT\x04";
// The pre-filter row names travel only for filesystem visits. Card keys
// remain local even when the current selection has been filtered out.
const FILTER_VERSION: &[u8] = b"NWT\x05";
// A frame containing a group or a restorable row position in local history
// retains folder identities for both history stacks.
const SELECTION_VERSION: &[u8] = b"NWT\x06";
// One bit per pane. The receiver regenerates thumbnails from its own view.
const GALLERY_VERSION: &[u8] = b"NWT\x07";
// Pages of labels. The byte of views is always there and can be zero.
const LABEL_VERSION: &[u8] = b"NWT\x08";
const MAX_GROUP: usize = 100_000;
const MAX_UNITS: usize = 32767;
type Identity = [u8; 24];

fn page_tag(page: Option<Page>) -> u8 {
    match page {
        None => 0,
        Some(Page::Home) => 1,
        Some(Page::Favorites) => 2,
        Some(Page::Label(label)) => 3 + label as u8,
    }
}

#[derive(Debug)]
pub struct State {
    pub panes: Vec<Panel>,
    pub left: usize,
    pub active: usize,
    pub zoomed: bool,
    pub splits: Splits,
}

#[derive(Debug)]
pub struct Panel {
    pub location: Location,
    pub position: FolderPosition,
    pub draft: Option<String>,
    pub searching: bool,
    pub hidden: bool,
    pub system: bool,
    pub gallery: bool,
    pub sort: Sort,
}

fn valid(ok: bool) -> io::Result<()> {
    if ok {
        Ok(())
    } else {
        Err(io::ErrorKind::InvalidData.into())
    }
}

fn layout(count: usize, left: usize, active: usize, zoomed: bool) -> io::Result<()> {
    valid(
        active < count
            && matches!((count, left), (1 | 2, 1) | (3, 1 | 2) | (4, 2))
            && (!zoomed || count > 1),
    )
}

fn validate_splits(splits: Splits, count: usize, left: usize) -> io::Result<()> {
    let mut visible = splits;
    visible.retain_visible(count, left);
    valid(!splits.0.contains(&0) && visible == splits)
}

fn disk_path(path: &Path) -> io::Result<()> {
    let mut parts = path.components();
    valid(
        matches!(parts.next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
            && parts.next() == Some(Component::RootDir)
            && parts.all(
                |p| matches!(p, Component::Normal(n) if !n.as_encoded_bytes().contains(&b':')),
            ),
    )
}

fn identity(origin: FolderOrigin) -> io::Result<Identity> {
    let FolderOrigin::Local(id) = origin else {
        return Err(io::ErrorKind::InvalidData.into());
    };
    Ok(id)
}

fn row_name(name: &OsStr) -> io::Result<()> {
    valid(Path::new(name).file_name() == Some(name) && !name.as_encoded_bytes().contains(&b':'))
}

fn narrowed(kind: KindFilter, label: Option<Label>) -> bool {
    kind != KindFilter::All || label.is_some()
}

fn has_group(pos: &FolderPosition) -> bool {
    pos.rows.group.is_some()
        || pos
            .before_filter
            .as_ref()
            .is_some_and(|r| r.group.is_some())
}

fn remember_origin(v: &Visit) -> bool {
    // Even without a selection, going back or clearing a filter restores
    // the top row only when the receiver can verify the original folder.
    let positioned = |r: &RowPosition| r.selected.is_some() || r.first.is_some() || r.offset != 0;
    matches!(v.origin, FolderOrigin::Local(_))
        && (positioned(&v.position.rows)
            || v.position.before_filter.as_deref().is_some_and(positioned))
}

impl State {
    /// Called on the sender's worker. Never include stale entries or sizes.
    pub fn pack(&self) -> io::Result<Vec<u8>> {
        layout(self.panes.len(), self.left, self.active, self.zoomed)?;
        let mut highest_tag = 0;
        let mut filtered = false;
        let mut gallery = 0u8;
        for (n, pane) in self.panes.iter().enumerate() {
            gallery |= u8::from(pane.gallery) << n;
        }
        let mut selection = gallery != 0;
        for pane in &self.panes {
            let loc = &pane.location;
            let history = loc.back.iter().chain(&loc.forward);
            selection |= history.clone().any(remember_origin);
            for (page, pos) in std::iter::once((loc.page(), &pane.position))
                .chain(history.map(|v| (v.target.page(), &v.position)))
            {
                highest_tag = highest_tag.max(page_tag(page));
                filtered |= pos.before_filter.is_some() || narrowed(pos.kind, pos.label);
                selection |= has_group(pos);
            }
        }
        let tagged = filtered || selection || highest_tag != 0;
        let version = if highest_tag > 2 {
            LABEL_VERSION
        } else if gallery != 0 {
            GALLERY_VERSION
        } else if selection {
            SELECTION_VERSION
        } else if filtered {
            FILTER_VERSION
        } else if highest_tag == 2 {
            FAVORITES_VERSION
        } else if tagged {
            PAGE_VERSION
        } else if self.splits != Splits::default() {
            SIZED_VERSION
        } else {
            VERSION
        };
        let mut w = Writer(version.to_vec());
        w.0.extend([
            self.panes.len() as u8,
            self.left as u8,
            self.active as u8,
            self.zoomed as u8,
        ]);
        if version != VERSION {
            validate_splits(self.splits, self.panes.len(), self.left)?;
            for ratio in self.splits.0 {
                w.0.extend(ratio.to_le_bytes());
            }
        }
        if gallery != 0 || version == LABEL_VERSION {
            w.0.push(gallery);
        }
        for pane in &self.panes {
            let loc = &pane.location;
            if tagged {
                w.0.push(page_tag(loc.page()));
            }
            if let Some(path) = loc.folder() {
                disk_path(path)?;
                let current = FolderOrigin::read(path);
                let source = loc.listing.origin;
                valid(
                    source == current
                        || (source == FolderOrigin::Unread
                            && loc.listing.entries.is_empty()
                            && loc.listing.skipped == 0),
                )?;
                w.0.extend(identity(current)?);
            }
            w.visit(loc.folder(), &pane.position)?;
            let column = match pane.sort.column {
                Column::Name => 0,
                Column::Kind => 1,
                Column::Size => 2,
                Column::Modified => 3,
                Column::Label => 4,
                Column::Created => 5,
            };
            w.0.extend([
                column,
                pane.sort.descending as u8,
                pane.hidden as u8,
                pane.system as u8,
                pane.searching as u8,
                pane.draft.is_some() as u8,
            ]);
            if let Some(draft) = &pane.draft {
                w.string(draft.as_ref())?;
            }
            w.0.extend([loc.back.len() as u8, loc.forward.len() as u8]);
            for v in loc.back.iter().chain(&loc.forward) {
                if tagged {
                    w.0.push(page_tag(v.target.page()));
                }
                w.visit(v.target.folder(), &v.position)?;
                if selection && v.target.folder().is_some() {
                    match v.origin {
                        FolderOrigin::Unread => w.0.push(0),
                        FolderOrigin::Unverified => w.0.push(1),
                        FolderOrigin::Local(id) => {
                            w.0.push(2);
                            w.0.extend(id);
                        }
                    }
                }
            }
        }
        valid(w.0.len() <= MAX_BYTES)?;
        Ok(w.0)
    }

    /// Validate the complete frame before any filesystem access. A mismatch
    /// in even one pane fails the entire handoff, never just that pane.
    pub fn unpack(bytes: &[u8], cancelled: impl Fn() -> bool) -> io::Result<Self> {
        let (mut state, ids) = Self::decode(bytes)?;
        for (index, &expected) in ids.iter().enumerate() {
            if cancelled() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let Some(expected) = expected else { continue };
            let (earlier, current) = state.panes.split_at_mut(index);
            let loc = &mut current[0].location;
            // A fresh split can have four views of one very large folder.
            // Share only the immutable listing, never filters or row indices.
            if let Some(previous) = earlier.iter().zip(&ids).find_map(|(p, &id)| {
                (id == Some(expected) && p.location.path.as_os_str() == loc.path.as_os_str())
                    .then_some(&p.location)
            }) {
                loc.listing = previous.listing.clone();
                continue;
            }
            let origin = FolderOrigin::read(&loc.path);
            valid(identity(origin)? == expected)?;
            let listing = Listing {
                origin,
                ..Default::default()
            };
            loc.listing = Arc::new(listing.read_entries(&loc.path, &cancelled)?);
        }
        Ok(state)
    }

    fn decode(bytes: &[u8]) -> io::Result<(Self, Vec<Option<Identity>>)> {
        let labelled = bytes.starts_with(LABEL_VERSION);
        let has_views = labelled || bytes.starts_with(GALLERY_VERSION);
        let selection = has_views || bytes.starts_with(SELECTION_VERSION);
        let filtered = selection || bytes.starts_with(FILTER_VERSION);
        let max_tag = if labelled {
            6
        } else if filtered || bytes.starts_with(FAVORITES_VERSION) {
            2
        } else if bytes.starts_with(PAGE_VERSION) {
            1
        } else {
            0
        };
        let tagged = max_tag > 0;
        let sized = tagged || bytes.starts_with(SIZED_VERSION);
        valid(bytes.len() <= MAX_BYTES && (sized || bytes.starts_with(VERSION)))?;
        let mut r = Reader {
            data: &bytes[VERSION.len()..],
            filtered,
            selection,
        };
        let [count, left, active] = r.take()?.map(usize::from);
        let zoomed = r.boolean()?;
        layout(count, left, active, zoomed)?;
        let mut splits = Splits::default();
        if sized {
            for ratio in &mut splits.0 {
                *ratio = u16::from_le_bytes(r.take()?);
            }
            validate_splits(splits, count, left)?;
        }
        let mut gallery = 0;
        if has_views {
            [gallery] = r.take()?;
            valid((labelled || gallery != 0) && gallery < (1u8 << count))?;
        }
        let mut panes = Vec::with_capacity(count);
        let mut ids = Vec::with_capacity(count);
        for index in 0..count {
            let page = r.page(max_tag)?;
            ids.push(if page.is_some() {
                None
            } else {
                Some(r.take()?)
            });
            let Visit {
                target, position, ..
            } = r.visit(page)?;
            let column = match r.take()? {
                [0] => Column::Name,
                [1] => Column::Kind,
                [2] => Column::Size,
                [3] => Column::Modified,
                [4] => Column::Label,
                [5] => Column::Created,
                _ => return Err(io::ErrorKind::InvalidData.into()),
            };
            let sort = Sort {
                column,
                descending: r.boolean()?,
            };
            let hidden = r.boolean()?;
            let system = r.boolean()?;
            let searching = r.boolean()?;
            let draft = if r.boolean()? { Some(r.text()?) } else { None };
            let [back, forward] = r.take()?.map(usize::from);
            valid(back + forward <= HISTORY_LIMIT)?;
            let mut location = match target {
                Destination::Folder(path) => Location::new(path),
                Destination::Page(page) => Location::for_page(page),
            };
            for _ in 0..back {
                let page = r.page(max_tag)?;
                location.back.push_back(r.history(page)?);
            }
            for _ in 0..forward {
                let page = r.page(max_tag)?;
                location.forward.push(r.history(page)?);
            }
            panes.push(Panel {
                location,
                position,
                draft,
                searching,
                hidden,
                system,
                gallery: gallery & (1 << index) != 0,
                sort,
            });
        }
        valid(r.data.is_empty())?;
        Ok((
            Self {
                panes,
                left,
                active,
                zoomed,
                splits,
            },
            ids,
        ))
    }
}

struct Writer(Vec<u8>);

impl Writer {
    fn string(&mut self, s: &OsStr) -> io::Result<()> {
        let start = self.0.len();
        self.0.extend([0, 0]);
        for (i, unit) in s.encode_wide().enumerate() {
            valid(i < MAX_UNITS && unit != 0 && self.0.len() <= MAX_BYTES - 2)?;
            self.0.extend(unit.to_le_bytes());
        }
        let units = (self.0.len() - start - 2) / 2;
        self.0[start..start + 2].copy_from_slice(&(units as u16).to_le_bytes());
        Ok(())
    }

    fn visit(&mut self, path: Option<&Path>, pos: &FolderPosition) -> io::Result<()> {
        if let Some(path) = path {
            disk_path(path)?;
            self.string(path.as_os_str())?;
        }
        self.string(pos.filter.as_ref())?;
        self.rows(&pos.rows, path.is_none())?;
        if self.0[3] >= FILTER_VERSION[3] {
            valid(path.is_some() || !narrowed(pos.kind, pos.label))?;
            let label = pos.label.map_or(0, |label| label as u8 + 1);
            self.0.extend([
                pos.kind as u8 | label << 4,
                pos.before_filter.is_some() as u8,
            ]);
            if let Some(rows) = &pos.before_filter {
                valid(narrowed(pos.kind, pos.label) || !pos.filter.trim().is_empty())?;
                self.rows(rows, path.is_none())?;
            }
        }
        Ok(())
    }

    fn rows(&mut self, pos: &RowPosition, page: bool) -> io::Result<()> {
        for name in [pos.selected.as_deref(), pos.first.as_deref()] {
            if let Some(name) = name {
                valid(!page)?;
                row_name(name)?;
            }
            self.string(name.unwrap_or_default())?;
        }
        let offset = u32::try_from(pos.offset).map_err(|_| io::ErrorKind::InvalidData)?;
        self.0.extend(offset.to_le_bytes());
        if self.0[3] >= SELECTION_VERSION[3] {
            let Some(group) = &pos.group else {
                self.0.extend(0u32.to_le_bytes());
                return Ok(());
            };
            valid(!page && pos.selected.is_none() && (2..=MAX_GROUP).contains(&group.names.len()))?;
            self.0.extend((group.names.len() as u32).to_le_bytes());
            let mut seen = HashSet::new();
            for name in &group.names {
                row_name(name)?;
                valid(seen.insert(name))?;
                self.string(name)?;
            }
            for name in [group.focus.as_deref(), group.mark.as_deref()] {
                if let Some(name) = name {
                    row_name(name)?;
                }
                self.string(name.unwrap_or_default())?;
            }
        }
        Ok(())
    }
}

struct Reader<'a> {
    data: &'a [u8],
    filtered: bool,
    selection: bool,
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let (v, rest) = self
            .data
            .split_first_chunk()
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        self.data = rest;
        Ok(*v)
    }

    fn boolean(&mut self) -> io::Result<bool> {
        let [n] = self.take()?;
        valid(n <= 1)?;
        Ok(n == 1)
    }

    fn string(&mut self) -> io::Result<OsString> {
        let n = usize::from(u16::from_le_bytes(self.take()?));
        valid(n <= MAX_UNITS && n <= self.data.len() / 2)?;
        let mut units = Vec::with_capacity(n);
        for _ in 0..n {
            let unit = u16::from_le_bytes(self.take()?);
            valid(unit != 0)?;
            units.push(unit);
        }
        Ok(OsString::from_wide(&units))
    }

    fn text(&mut self) -> io::Result<String> {
        self.string()?
            .into_string()
            .map_err(|_| io::ErrorKind::InvalidData.into())
    }

    fn name(&mut self) -> io::Result<Option<OsString>> {
        let value = self.string()?;
        if value.is_empty() {
            return Ok(None);
        }
        row_name(&value)?;
        Ok(Some(value))
    }

    fn page(&mut self, max_tag: u8) -> io::Result<Option<Page>> {
        if max_tag == 0 {
            return Ok(None);
        }
        match self.take()? {
            [0] => Ok(None),
            [1] => Ok(Some(Page::Home)),
            [2] if max_tag >= 2 => Ok(Some(Page::Favorites)),
            [n @ 3..=6] if n <= max_tag => Ok(Some(Page::Label(Label::ALL[usize::from(n) - 3]))),
            _ => Err(io::ErrorKind::InvalidData.into()),
        }
    }

    fn rows(&mut self, page: Option<Page>) -> io::Result<RowPosition> {
        let mut rows = RowPosition {
            selected: self.name()?,
            group: None,
            first: self.name()?,
            offset: u32::from_le_bytes(self.take()?) as usize,
            home_focus: None,
        };
        valid(page.is_none() || (rows.selected.is_none() && rows.first.is_none()))?;
        if self.selection {
            let n = u32::from_le_bytes(self.take()?) as usize;
            if n != 0 {
                valid(page.is_none() && rows.selected.is_none())?;
                // A nonempty name needs a length and at least one UTF-16 unit.
                valid((2..=MAX_GROUP).contains(&n) && n <= self.data.len() / 4)?;
                let mut names = Vec::with_capacity(n);
                for _ in 0..n {
                    names.push(self.name()?.ok_or(io::ErrorKind::InvalidData)?);
                }
                valid(names.iter().collect::<HashSet<_>>().len() == n)?;
                rows.group = Some(Arc::new(RowGroup {
                    names,
                    focus: self.name()?,
                    mark: self.name()?,
                }));
            }
        }
        Ok(rows)
    }

    fn history(&mut self, page: Option<Page>) -> io::Result<Visit> {
        let mut v = self.visit(page)?;
        if self.selection && page.is_none() {
            v.origin = match self.take()? {
                [0] => FolderOrigin::Unread,
                [1] => FolderOrigin::Unverified,
                [2] => FolderOrigin::Local(self.take()?),
                _ => return Err(io::ErrorKind::InvalidData.into()),
            };
        }
        Ok(v)
    }

    fn visit(&mut self, page: Option<Page>) -> io::Result<Visit> {
        let target = if let Some(page) = page {
            Destination::Page(page)
        } else {
            let value = PathBuf::from(self.string()?);
            disk_path(&value)?;
            Destination::Folder(value)
        };
        let filter = self.text()?;
        let rows = self.rows(page)?;
        let (kind, label) = if self.filtered {
            let [tag] = self.take()?;
            let kind = KindFilter::OPTIONS.get(usize::from(tag & 15));
            let label = match tag >> 4 {
                0 => None,
                n => Some(
                    *Label::ALL
                        .get(usize::from(n) - 1)
                        .ok_or(io::ErrorKind::InvalidData)?,
                ),
            };
            (*kind.ok_or(io::ErrorKind::InvalidData)?, label)
        } else {
            (KindFilter::All, None)
        };
        valid(page.is_none() || !narrowed(kind, label))?;
        let before_filter = if self.filtered && self.boolean()? {
            valid(narrowed(kind, label) || !filter.trim().is_empty())?;
            Some(Box::new(self.rows(page)?))
        } else {
            None
        };
        let position = FolderPosition {
            filter,
            kind,
            label,
            rows,
            before_filter,
            subfolders: None,
        };
        Ok(Visit {
            target,
            position,
            origin: FolderOrigin::Unread,
        })
    }
}

#[cfg(test)]
mod tests;
