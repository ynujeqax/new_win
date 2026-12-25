//! Whole rows move to the next page. The groups use different column counts,
//! so vertical navigation follows the nearest card centre.
use super::super::CARD_COUNT;
use crate::{theme::size, workspace::chrome::Area};

/// From the end of a group to the cards of the next one. Its heading is a
/// line of 18 with the usual distances around it.
const PART: i32 = size::SECTION + 18 + size::GAP;
/// From the top of a heading to its cards. The control is higher than the line.
const HEADING: i32 = 37;

#[derive(Default)]
pub(super) struct Page {
    pub start: usize,
    pub folders: Option<i32>,
    pub rest: Option<i32>,
    pub recent: Option<i32>,
    pub slots: Vec<[i32; 4]>,
}

impl Page {
    pub fn end(&self) -> usize {
        self.start + self.slots.len()
    }

    pub fn vertical(&self, slot: usize, down: bool) -> Option<usize> {
        let [x, y, w, _] = *self.slots.get(slot)?;
        self.slots
            .iter()
            .enumerate()
            .filter(|(_, r)| if down { r[1] > y } else { r[1] < y })
            .min_by_key(|(_, r)| ((r[1] - y).abs(), (r[0] + r[2] / 2 - x - w / 2).abs()))
            .map(|(n, _)| self.start + n)
    }
}

/// Where the first cards are.
fn top(a: Area) -> i32 {
    if a.h >= 640 { 226 } else { 193 }
}

/// Cards end above this line.
fn bottom(a: Area) -> i32 {
    a.h - 55
}

fn inner(a: Area) -> i32 {
    a.width - 2 * size::PAGE
}

/// Folders, then the drives or the files of Favorites. Low cards of folders
/// are only for a window where they save a page.
pub(super) fn pages(a: Area, cards: [usize; 2], favorites: bool) -> Vec<Page> {
    let usual = arrange(a, cards, favorites, false);
    if usual.len() == 1 {
        return usual;
    }
    let low = arrange(a, cards, favorites, true);
    if low.len() < usual.len() { low } else { usual }
}

/// Where the rows below the last card begin, and how many have room there.
fn below(a: Area, page: &Page) -> (i32, usize) {
    let y = match page.slots.last() {
        Some(&[_, y, _, height]) => y + height + PART,
        None => top(a),
    };
    let room = (bottom(a) - size::ROW - y).div_euclid(size::ROW_STEP) + 1;
    let free = CARD_COUNT - page.slots.len();
    (y, usize::try_from(room).unwrap_or(0).min(free))
}

/// How many rows can follow these cards without another page.
pub(super) fn room(a: Area, cards: [usize; 2]) -> usize {
    pages(a, cards, false)
        .last()
        .map_or(0, |page| below(a, page).1)
}

/// Rows over the whole width at the end of the last page.
pub(super) fn add_rows(a: Area, pages: &mut [Page], count: usize) {
    let Some(page) = pages.last_mut().filter(|_| count > 0) else {
        return;
    };
    let (first, room) = below(a, page);
    let count = count.min(room);
    if count > 0 {
        page.recent = Some(first - HEADING);
    }
    page.slots.extend((0..count as i32).map(|n| {
        let y = first + n * size::ROW_STEP;
        [a.x + size::PAGE, y, inner(a), size::ROW]
    }));
}

fn arrange(a: Area, [folders, rest]: [usize; 2], favorites: bool, low: bool) -> Vec<Page> {
    let first = top(a);
    let mut y = first;
    let mut index = 0;
    let mut pages = Vec::new();
    let mut page = Page::default();
    // The least width of a card and its height.
    let folder = if low { (206, 64) } else { (174, 118) };
    // File cards retain their caption even on the shortest window.
    let other = if favorites {
        (274, (bottom(a) - first).clamp(140, 300))
    } else {
        (314, 96)
    };
    for (of_folders, count, (least, height)) in [(true, folders, folder), (false, rest, other)] {
        if count == 0 {
            continue;
        }
        if index > 0 {
            y += PART - size::GAP;
        }
        // The cards of every group fill the width, so all end at one line.
        let width = inner(a) + size::GAP;
        let columns = (width / (least + size::GAP)).clamp(1, CARD_COUNT as i32);
        let left_of = |column: i32| a.x + size::PAGE + column * width / columns;
        let mut left = count;
        while left > 0 {
            let row = left.min(columns as usize);
            if !page.slots.is_empty()
                && (y + height > bottom(a) || page.slots.len() + row > CARD_COUNT)
            {
                pages.push(page);
                page = Page {
                    start: index,
                    ..Page::default()
                };
                y = first;
            }
            let heading = if of_folders {
                &mut page.folders
            } else {
                &mut page.rest
            };
            heading.get_or_insert(y - HEADING);
            page.slots.extend((0..row as i32).map(|column| {
                let x = left_of(column);
                [x, y, left_of(column + 1) - size::GAP - x, height]
            }));
            y += height + size::GAP;
            index += row;
            left -= row;
        }
    }
    pages.push(page);
    pages
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(w: i32, h: i32) -> Area {
        let x = if w >= 866 { 216 } else { 10 };
        Area {
            w,
            h,
            x,
            width: w - x - 10,
            rail: x == 216,
        }
    }

    #[test]
    fn cards_fill_the_width_and_arrows_track_centres_between_groups() {
        let grid = pages(area(1584, 960), [7, 4], false);
        assert_eq!(grid.len(), 1);
        let p = &grid[0];
        assert_eq!(p.slots[0], [242, 226, 174, 118]);
        assert_eq!(p.slots[6], [1373, 226, 175, 118]);
        assert_eq!(p.slots[7], [242, 408, 316, 96]);
        assert_eq!(p.slots[10], [1232, 408, 316, 96]);
        assert_eq!((p.folders, p.rest), (Some(189), Some(371)));
        assert_eq!(p.vertical(6, true), Some(10));
        assert_eq!(p.vertical(7, false), Some(0));
        assert_eq!(p.vertical(10, true), None);
        let grid = pages(area(1584, 960), [4, 4], true);
        assert_eq!(grid.len(), 1);
        let p = &grid[0];
        assert_eq!(p.slots[4], [242, 408, 316, 300]);
        assert_eq!(p.vertical(7, false), Some(3));
    }

    #[test]
    fn columns_of_different_cards_meet_at_the_usual_size() {
        let a = area(1184, 896);
        let mut grid = pages(a, [7, 2], false);
        assert_eq!(room(a, [7, 2]), 4);
        add_rows(a, &mut grid, 8);
        assert_eq!(grid.len(), 1);
        let p = &grid[0];
        assert_eq!(p.slots[0], [242, 226, 216, 118]);
        assert_eq!(p.slots[2][0], p.slots[8][0]);
        let end = |slot: [i32; 4]| slot[0] + slot[2];
        assert_eq!([3, 8, 9].map(|n| end(p.slots[n])), [1148; 3]);
        assert_eq!(p.slots[7][1] - p.slots[6][1] - 118, PART);
        assert_eq!(p.slots[9], [242, 700, 906, 33]);
        assert_eq!(p.recent, Some(663));
        assert_eq!(p.end(), 13);
        assert_eq!(p.vertical(9, true), Some(10));
        assert_eq!(p.vertical(9, false), Some(7));
    }

    #[test]
    fn low_cards_save_a_page_and_are_not_used_otherwise() {
        let height = |h, pins| {
            let grid = pages(area(1184, h), [pins, 2], false);
            (grid.len(), grid[0].slots[0][3])
        };
        assert_eq!(height(620, 7), (1, 64));
        assert_eq!(height(550, 7), (1, 64));
        assert_eq!(height(896, 7), (1, 118));
        // Two pages are two pages with both kinds.
        assert_eq!(height(420, 4), (2, 118));
    }

    #[test]
    fn rows_never_make_a_page_and_leave_no_heading_alone() {
        for h in 420..1000 {
            let a = area(1184, h);
            let mut grid = pages(a, [7, 2], false);
            let before = grid.len();
            add_rows(a, &mut grid, 8);
            assert_eq!(grid.len(), before);
            let last = grid.last().unwrap();
            let rows = last.end() - 9;
            assert_eq!(rows, room(a, [7, 2]).min(8));
            assert_eq!(last.recent.is_some(), rows > 0);
            let [_, y, _, height] = *last.slots.last().unwrap();
            assert!(y + height <= h - 55, "{h}");
        }
        // A filter can leave nothing but files.
        let a = area(1184, 896);
        let mut grid = pages(a, [0, 0], false);
        add_rows(a, &mut grid, 1);
        assert_eq!(grid[0].slots, [[242, 226, 906, 33]]);
    }

    #[test]
    fn narrow_tall_and_full_pages_never_clip_or_skip_a_card() {
        for w in [640, 641, 810, 936, 975, 1160, 1280, 1584, 2560, 3840] {
            for h in [420, 465, 570, 639, 640, 720, 960, 1080, 2160] {
                let a = area(w, h);
                for (pins, drives, favorites) in [
                    (0, 0, false),
                    (0, 26, false),
                    (1, 0, false),
                    (6, 4, false),
                    (256, 26, false),
                    (0, 256, true),
                    (4, 4, true),
                    (75, 181, true),
                    (256, 0, true),
                ] {
                    let mut offset = 0;
                    let mut grid = pages(a, [pins, drives], favorites);
                    let rows = if favorites { 0 } else { 8 };
                    add_rows(a, &mut grid, rows);
                    for page in grid {
                        assert_eq!(page.start, offset);
                        assert!(page.slots.len() <= CARD_COUNT);
                        assert!(pins + drives == 0 || !page.slots.is_empty());
                        for (i, &[left, top, width, height]) in page.slots.iter().enumerate() {
                            assert!(left >= a.x + 26 && left + width <= w - 35);
                            assert!(top >= 193 && top + height <= h - 55);
                            for r in &page.slots[..i] {
                                assert!(r[0] + r[2] <= left || r[1] + r[3] <= top);
                            }
                        }
                        offset = page.end();
                    }
                    assert!((pins + drives..=pins + drives + rows).contains(&offset));
                }
            }
        }
    }
}
