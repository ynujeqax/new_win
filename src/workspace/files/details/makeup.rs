//! What the open folder is made of, while none of its rows is chosen. It
//! counts the whole listing, so a filter does not change it.
use super::*;
use std::cmp::Reverse;

/// The most kinds of files and the most large files that are shown.
pub(in crate::workspace::files) const PARTS: usize = 5;
pub(in crate::workspace::files) const LARGEST: usize = 3;

/// The numbers of a listing for one rule about hidden and protected objects.
/// They are counted once.
pub(super) type Kept = (Weak<Listing>, (bool, bool), Rc<Makeup>);

/// The files of one kind.
#[derive(Debug, PartialEq)]
struct Part {
    kind: KindFilter,
    /// The sign and its colour, as the largest of these files has them.
    sign: (&'static str, u32),
    bytes: u64,
}

#[derive(Debug, Default)]
pub(super) struct Makeup {
    pub folders: usize,
    pub files: usize,
    pub bytes: u64,
    /// The kinds with the most bytes go first.
    parts: Vec<Part>,
    /// The largest files by their numbers in the listing.
    largest: Vec<usize>,
}

/// "2 folders · 18 files". Nothing for an empty folder.
pub(super) fn counts(win: &Window, folders: usize, files: usize) -> String {
    let count = |n: usize, en, uk| (n > 0).then(|| format!("{n} {}", win.noun(n as u64, en, uk)));
    let counts = [
        count(folders, ["folder", "folders"], ["папка", "папки", "папок"]),
        count(files, ["file", "files"], ["файл", "файли", "файлів"]),
    ];
    counts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// A part of the whole in thousandths.
fn share(part: u64, whole: u64) -> u16 {
    (u128::from(part) * 1_000 / u128::from(whole.max(1))) as u16
}

impl Makeup {
    fn of(listing: &Listing, hidden: bool, system: bool) -> Self {
        let mut made = Self::default();
        // Every kind with its bytes and its largest file. The first of equal
        // files counts, and it also puts equal kinds in order.
        let mut kinds: Vec<(KindFilter, u64, (u64, usize))> = Vec::new();
        for (n, entry) in listing.entries.iter().enumerate() {
            if entry.hidden && !hidden || entry.system && !system {
                continue;
            }
            if entry.folder {
                made.folders += 1;
                continue;
            }
            let size = entry.size.unwrap_or(0);
            made.files += 1;
            made.bytes = made.bytes.saturating_add(size);
            let larger = |&i: &usize| listing.entries[i].size.unwrap_or(0) >= size;
            let place = made.largest.partition_point(larger);
            if size > 0 && place < LARGEST {
                made.largest.truncate(LARGEST - 1);
                made.largest.insert(place, n);
            }
            let kind = KindFilter::of(entry);
            match kinds.iter_mut().find(|part| part.0 == kind) {
                Some((_, bytes, largest)) => {
                    *bytes = bytes.saturating_add(size);
                    if size > largest.0 {
                        *largest = (size, n);
                    }
                }
                None => kinds.push((kind, size, (size, n))),
            }
        }
        kinds.sort_by_key(|&(_, bytes, (size, n))| (Reverse(bytes), Reverse(size), n));
        let parts = kinds.into_iter().map(|(kind, bytes, (_, n))| Part {
            kind,
            // The others have nothing in common but the sign of any file.
            sign: match kind {
                KindFilter::Files => ("\u{e7c3}", 0xc0c0c0),
                _ => model::entry_icon(&listing.entries[n]),
            },
            bytes,
        });
        made.parts = parts.collect();
        made.parts.truncate(PARTS);
        // The line under the name already tells everything about one kind.
        if made.parts.len() == 1 {
            made.parts.clear();
        }
        made
    }

    pub(super) fn line(&self, win: &Window) -> String {
        let mut line = counts(win, self.folders, self.files);
        if self.files > 0 {
            line.push_str(&format!(" · {}", bytes(self.bytes, win.uk())));
        }
        line
    }
}

impl Files {
    pub(super) fn makeup(&self) -> Option<Rc<Makeup>> {
        let p = self.pane();
        if !p.loaded || p.unavailable {
            return None;
        }
        let (listing, rule) = (&p.location.listing, (p.hidden, p.system));
        let mut kept = self.panel.makeup.borrow_mut();
        if let Some((of, by, made)) = &*kept
            && of.as_ptr() == Arc::as_ptr(listing)
            && *by == rule
        {
            return Some(made.clone());
        }
        let made = Rc::new(Makeup::of(listing, rule.0, rule.1));
        *kept = Some((Arc::downgrade(listing), rule, made.clone()));
        Some(made)
    }

    /// Fills the rows. The layout decides which of them have room.
    pub(super) fn show_makeup(&self, win: &Window) -> Fill {
        let Some(made) = self.makeup() else {
            return Fill::None;
        };
        let p = self.pane();
        let mut plain = None;
        for (n, part) in made.parts.iter().enumerate() {
            let (glyph, tint) = part.sign;
            let share = Some(share(part.bytes, made.bytes));
            let size = bytes(part.bytes, win.uk());
            // The filter for files leaves every file, so this row is no button.
            if part.kind == KindFilter::Files {
                let name = win.tr("Other files", "Інші файли");
                plain = Some(n);
                win.lettering(DETAIL_ROW, Text::SidePart { glyph, tint, share });
                win.text(DETAIL_ROW, &format!("{name}\n{size}"));
                // The share can change while the words stay.
                win.repaint(DETAIL_ROW);
                continue;
            }
            let name = Self::kind_label(win, part.kind);
            let active = p.kind == part.kind;
            let state = match active {
                true => win.tr(", selected", ", вибрано"),
                false => "",
            };
            win.draw_button(
                DETAIL_PART + n as u16,
                &format!("{name}: {size}{state}"),
                Button {
                    label: format!("{name}\n{size}"),
                    glyph: glyph.into(),
                    dot: Some(tint),
                    active,
                    frame: Some(Face::Part(share)),
                    ..Default::default()
                },
            );
        }
        // In a short folder all files can be compared in the list.
        let rows = made.folders + made.files;
        let whole = p.filtered() || p.depth.active() || rows <= win.full_rows(self.list());
        let largest = if whole { &[][..] } else { &made.largest };
        for (id, &n) in (DETAIL_LARGE..).zip(largest) {
            let entry = &p.location.listing.entries[n];
            let (glyph, tint) = model::entry_icon(entry);
            let name = entry.name.to_string_lossy();
            let size = bytes(entry.size.unwrap_or(0), win.uk());
            win.draw_button(
                id,
                &format!("{name}: {size}"),
                Button {
                    label: format!("{name}\n{size}"),
                    glyph: glyph.into(),
                    dot: Some(tint),
                    frame: Some(Face::Part(None)),
                    ..Default::default()
                },
            );
        }
        Fill::Makeup {
            parts: made.parts.len(),
            plain,
            largest: largest.len(),
        }
    }

    /// Leaves only the files of this kind. The second press shows all again.
    pub(super) fn choose_part(&mut self, win: &Window, n: usize) {
        let made = self.makeup();
        let Some(part) = made.as_ref().and_then(|made| made.parts.get(n)) else {
            return;
        };
        let kind = match self.pane().kind == part.kind {
            true => KindFilter::All,
            false => part.kind,
        };
        self.apply_filter(win, kind);
    }

    pub(super) fn choose_large(&mut self, win: &Window, n: usize) {
        let made = self.makeup();
        let Some(&source) = made.as_ref().and_then(|made| made.largest.get(n)) else {
            return;
        };
        let (p, id) = (self.pane(), self.list());
        let row = (0..p.view.len()).find(|&row| p.view.index(row) == Some(source));
        if !p.ready() || self.filter_pending || row.is_none() {
            return;
        }
        win.rows(id, p.view.clone(), row, true);
        self.select(win, id);
        win.focus(self.content_focus());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use new_win::files::Entry;

    fn listing(rows: &[(&str, Option<u64>)]) -> Listing {
        let entry = |&(name, size): &(&str, Option<u64>)| {
            Entry::named(name.into(), size.is_none(), size.unwrap_or(0), None)
        };
        Listing {
            entries: rows.iter().map(entry).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_folder_is_counted_by_kinds_with_the_largest_first() {
        let mut listing = listing(&[
            ("Textures", None),
            ("a.png", Some(30)),
            ("b.zip", Some(500)),
            ("c.PNG", Some(80)),
            ("d.rs", Some(200)),
            ("e", Some(90)),
            ("empty.mp3", Some(0)),
            ("secret.mp4", Some(9_000)),
            ("desktop.ini", Some(7_000)),
        ]);
        listing.entries[7].hidden = true;
        listing.entries[8].system = true;
        let made = Makeup::of(&listing, false, false);
        assert_eq!((made.folders, made.files, made.bytes), (1, 6, 900));
        let parts: Vec<_> = made.parts.iter().map(|p| (p.kind, p.bytes)).collect();
        use KindFilter::{Archives, Audio, Images};
        assert_eq!(parts[0], (Archives, 500));
        assert_eq!(parts.last(), Some(&(Audio, 0)));
        assert!(parts.contains(&(Images, 110)));
        assert_eq!(made.largest, [2, 4, 5]);
        // Hidden and protected files are counted when the list shows them.
        let made = Makeup::of(&listing, true, true);
        assert_eq!((made.files, made.largest[..2].to_vec()), (8, vec![7, 8]));
        assert!(made.parts.len() <= PARTS);
        assert_eq!(Makeup::of(&Listing::default(), true, true).files, 0);
    }

    #[test]
    fn a_share_never_leaves_its_bar() {
        assert_eq!([share(0, 0), share(1, 3), share(3, 3)], [0, 333, 1_000]);
        assert_eq!(share(u64::MAX, u64::MAX), 1_000);
    }
}
