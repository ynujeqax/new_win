//! Windows considers most of the spacing between two icons part of an
//! item, but only part of the painted caption a label. Share one geometry
//! for pointing, temporary highlights, and the final range of indices.
use super::*;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::workspace) enum Mode {
    Replace,
    Add,
    Toggle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::workspace) struct Band {
    rect: RECT,
    mode: Mode,
}

impl Band {
    pub(in crate::workspace) fn between(a: POINT, b: POINT, mode: Mode) -> Self {
        Self {
            rect: RECT {
                left: a.x.min(b.x),
                right: a.x.max(b.x) + 1,
                top: a.y.min(b.y),
                bottom: a.y.max(b.y) + 1,
            },
            mode,
        }
    }

    pub(super) fn selected(self, item: RECT, selected: bool) -> bool {
        let r = self.rect;
        let hit = r.left < item.right
            && r.right > item.left
            && r.top < item.bottom
            && r.bottom > item.top;
        match self.mode {
            Mode::Replace => hit,
            Mode::Add => hit || selected,
            Mode::Toggle => hit ^ selected,
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::workspace) struct Slots {
    grid: Grid,
    first: RECT,
    columns: usize,
    count: usize,
    pub(in crate::workspace) client: RECT,
}

// Half-open interval of cells whose painted targets overlap [lo, hi).
// Negative starts are normal after scrolling down from the press point.
fn span(lo: i32, hi: i32, start: i32, end: i32, pitch: i32, count: usize) -> Range<usize> {
    let limit = |v: i32| ((v.div_euclid(pitch) + 1).max(0) as usize).min(count);
    limit(lo - end)..limit(hi - start - 1)
}

impl Slots {
    pub(in crate::workspace) fn read(hwnd: HWND, grid: Grid) -> Option<Self> {
        let mut client = RECT::default();
        unsafe { GetClientRect(hwnd, &mut client).ok()? };
        if client.right <= 0 || client.bottom <= 0 {
            return None;
        }
        Some(Self {
            grid,
            client,
            first: grid.target(row_bounds(hwnd, 0)?),
            columns: (client.right / grid.dx).max(1) as usize,
            count: usize::try_from(send(hwnd, LVM_GETITEMCOUNT, 0, 0)).ok()?,
        })
    }

    pub(in crate::workspace) fn origin(self) -> POINT {
        POINT {
            x: self.first.left,
            y: self.first.top,
        }
    }

    pub(in crate::workspace) fn hit(self, pt: POINT) -> Option<usize> {
        if !(0..self.client.right).contains(&pt.x) || !(0..self.client.bottom).contains(&pt.y) {
            return None;
        }
        self.items(Band::between(pt, pt, Mode::Replace)).next()
    }

    pub(in crate::workspace) fn items(self, band: Band) -> impl Iterator<Item = usize> {
        let r = band.rect;
        let f = self.first;
        let columns = self.columns;
        let horizontal = span(r.left, r.right, f.left, f.right, self.grid.dx, columns);
        let lines = if horizontal.is_empty() {
            0
        } else {
            self.count.div_ceil(columns)
        };
        let vertical = span(r.top, r.bottom, f.top, f.bottom, self.grid.dy, lines);

        vertical.flat_map(move |line| {
            let start = line * columns;
            start + horizontal.start..(start + horizontal.end).min(self.count)
        })
    }
}

pub(in crate::workspace) fn preview(id: u16, band: Option<Band>) -> bool {
    STATE.with_borrow_mut(|s| {
        let new = band.map(|b| (id, b));
        let changed = s.band != new;
        s.band = new;
        changed
    })
}

pub(in crate::workspace::controls) fn outline(dc: HDC, id: u16) {
    STATE.with_borrow(|s| {
        let (Some(t), Some((owner, band))) = (&s.theme, s.band) else {
            return;
        };
        if owner != id {
            return;
        }
        // A contrasting outside edge keeps the rectangle visible across
        // both dark cards and light image content. Reuse the stock brush.
        let mut r = band.rect;
        unsafe {
            let brush = HBRUSH(GetStockObject(DC_BRUSH).0);
            let prior = SetDCBrushColor(dc, t.bg);
            let outer = RECT {
                left: r.left - 1,
                top: r.top - 1,
                right: r.right + 1,
                bottom: r.bottom + 1,
            };
            FrameRect(dc, &outer, brush);
            SetDCBrushColor(dc, t.accent);
            for _ in 0..pixels(2, s.dpi) {
                if r.left >= r.right || r.top >= r.bottom {
                    break;
                }
                FrameRect(dc, &r, brush);
                r.left += 1;
                r.top += 1;
                r.right -= 1;
                r.bottom -= 1;
            }
            SetDCBrushColor(dc, prior);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_math_matches_individual_card_intersections_in_both_directions() {
        for dpi in [96, 120, 144, 168, 192] {
            for (width, height) in [
                (360, 200),
                (620, 217),
                (810, 460),
                (1040, 757),
                (1842, 1016),
            ] {
                let grid = Grid::fit(width, height, USUAL, dpi);
                let client = RECT {
                    right: pixels(width - 20, dpi),
                    bottom: pixels(height - 8, dpi),
                    ..Default::default()
                };
                let columns = (client.right / grid.dx).max(1) as usize;
                let count = columns * 7 - 1;
                let cell = |n: usize| {
                    let left = (n % columns) as i32 * grid.dx;
                    let top = (n / columns) as i32 * grid.dy - grid.dy / 2;
                    RECT {
                        left,
                        top,
                        right: left + grid.dx,
                        bottom: top + grid.dy,
                    }
                };
                let first = grid.target(cell(0));
                let slots = Slots {
                    grid,
                    client,
                    first,
                    columns,
                    count,
                };
                let xs = [
                    -1,
                    0,
                    first.left - 1,
                    first.left,
                    first.right - 1,
                    first.right,
                    grid.dx,
                    client.right - 1,
                ];
                let ys = [
                    -2 * grid.dy,
                    0,
                    first.bottom - 1,
                    first.bottom,
                    grid.dy,
                    client.bottom - 1,
                    8 * grid.dy,
                ];
                for x in xs {
                    for y in ys {
                        let a = POINT { x, y };
                        for b in [
                            a,
                            POINT { x: 1, y: 1 },
                            POINT {
                                x: client.right - 1,
                                y: client.bottom - 1,
                            },
                        ] {
                            let band = Band::between(a, b, Mode::Replace);
                            let expected = (0..count)
                                .filter(|&i| band.selected(grid.target(cell(i)), false))
                                .collect::<Vec<_>>();
                            assert_eq!(
                                slots.items(band).collect::<Vec<_>>(),
                                expected,
                                "{grid:?} {a:?} {b:?}"
                            );
                            assert!(slots.items(Band::between(b, a, Mode::Replace)).eq(expected));
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_single_hit_near_the_end_of_a_large_directory_stays_inside_its_last_row() {
        let grid = Grid::fit(1040, 757, USUAL, 192);
        let count = 100_000;
        let columns = 3;
        let top = -(((count - 1) / columns) as i32) * grid.dy;
        let first = grid.target(RECT {
            left: 0,
            right: grid.dx,
            top,
            bottom: top + grid.dy,
        });
        let client = RECT {
            right: 3 * grid.dx,
            bottom: 2 * grid.dy,
            ..Default::default()
        };
        let slots = Slots {
            grid,
            first,
            client,
            columns,
            count,
        };
        let point = POINT {
            x: grid.dx / 2,
            y: grid.dy / 2,
        };
        assert_eq!(slots.hit(point), Some(99_999));
        assert_eq!(
            slots.hit(POINT {
                x: point.x + grid.dx,
                ..point
            }),
            None
        );
        assert_eq!(slots.hit(POINT { x: -1, ..point }), None);
        assert_eq!(
            slots.hit(POINT {
                y: client.bottom,
                ..point
            }),
            None
        );
    }
}
