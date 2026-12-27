use super::*;

#[test]
fn the_numbers_in_the_tools_are_never_cut() {
    for dpi in [96, 120, 144, 192] {
        let t = crate::theme::Theme::new(dpi);
        let layout = Layout::new((1184, 896), dpi, true);
        let px = |units: i32| units * dpi as i32 / 96;
        let wide = |font, text: &str| crate::ink::measure(font, text).unwrap().0;
        for (text, all) in [
            ("Немає", 0),
            ("44 / 44", 44),
            ("444 / 444", 444),
            ("1000 / 1000", 1000),
        ] {
            let [_, [_, _, room, _]] = layout.search(all);
            assert!(wide(t.note, text) <= px(room), "{dpi} {text}");
        }
        for (text, count) in [("44", 44), ("444", 444), ("4444", 4444)] {
            let [(_, field), _] = layout.pager(count);
            assert!(wide(t.small, text) <= px(field - 14), "{dpi} {text}");
        }
    }
}

#[test]
fn gdi_keeps_the_correct_quadrant_when_panning_and_scales_without_overdraw() {
    use new_win::native::local::image::Bitmap;
    let surface = crate::surface::Surface::new(20, 20).unwrap();
    let dc = surface.destination();
    let image = Bitmap {
        source: (32, 32),
        width: 32,
        height: 32,
        pixels: (0..32u8)
            .flat_map(|y| (0..32u8).flat_map(move |x| [x, y, 255, 255]))
            .collect(),
    };
    let visible = RECT {
        left: 2,
        top: 2,
        right: 18,
        bottom: 18,
    };
    for y in [0, 4, 16] {
        for x in [0, 7, 16] {
            let dest = RECT {
                left: 2 - x,
                top: 2 - y,
                right: 34 - x,
                bottom: 34 - y,
            };
            assert!(paint::blit(dc, &image, dest, visible));
            for (u, v) in [(0, 0), (15, 0), (15, 15), (0, 15), (8, 8)] {
                assert_eq!(
                    surface.sample(2 + u, 2 + v) & 0xffffff,
                    0xff0000 | ((y + v) as u32) << 8 | (x + u) as u32
                );
            }
        }
    }
    let enlarged = RECT {
        left: -30,
        top: -30,
        right: 34,
        bottom: 34,
    };
    assert!(paint::blit(dc, &image, enlarged, visible));
    assert_eq!(surface.sample(2, 2) & 0xffffff, 0xff1010);
    assert_eq!(surface.sample(17, 17) & 0xffffff, 0xff1717);
    assert!(paint::blit(dc, &image, visible, visible));
    assert_eq!(surface.sample(2, 2) & 0xff0000, 0xff0000);
    for (x, y) in [(1, 1), (18, 18), (0, 10), (10, 19)] {
        assert_eq!(surface.sample(x, y), 0);
    }
}

#[test]
fn the_picture_of_an_album_leaves_room_for_the_names_and_the_buttons() {
    for height in 400..1400 {
        let layout = Layout {
            height,
            ..Layout::new((1300, 860), 96, false)
        };
        let stage = layout.stage(false);
        let Some([x, y, w, h]) = stage.art else {
            assert!(height < 600);
            continue;
        };
        assert!(height >= 580 && w == h && (96..=240).contains(&w));
        assert!((2 * x + w - layout.stage_width()).abs() <= 1);
        // As much is free above the picture as below the buttons.
        let (above, below) = (y - TOP, height - stage.row - 23);
        assert!(above >= 30 && (above - below).abs() <= 1, "{height}");
        assert!(y + h < stage.track[1] && stage.track[1] + stage.track[3] < stage.row - 23);
    }
}

#[test]
fn fit_preserves_dimensions_and_one_to_one_is_dpi_independent() {
    for dpi in [96, 120, 144, 168, 192] {
        let layout = Layout::new((1584, 960), dpi, false);
        assert_eq!(
            (layout.x, layout.y, layout.width, layout.height, layout.side),
            (228, 101, 1128, 757, 294)
        );
        let area = layout.viewport();
        for (width, height) in [
            (4096, 4096),
            (4096, 1200),
            (512, 2048),
            (1, 1),
            (1, 16384),
            (16384, 1),
        ] {
            let v = View {
                area,
                width,
                height,
            };
            let fit = v.image(Zoom::Fit);
            let (w, h) = (fit.right - fit.left, fit.bottom - fit.top);
            assert!(
                fit.left >= area.left
                    && fit.top >= area.top
                    && fit.right <= area.right
                    && fit.bottom <= area.bottom
            );
            assert!(
                w >= 1 && h >= 1 && (w == area.right - area.left || h == area.bottom - area.top)
            );
            assert!((w * height - h * width).abs() <= width.max(height));
            if width == 4096 && height == 4096 && dpi == 96 {
                assert_eq!(
                    (fit.left - layout.x, fit.top + TOP - layout.y - 54, w, h),
                    (112, 24, 609, 609)
                );
            }
            let actual = v.image(Zoom::ACTUAL);
            assert_eq!(
                (actual.right - actual.left, actual.bottom - actual.top),
                (width, height)
            );
        }
    }
    assert_eq!(Layout::new((820, 560), 96, false).side, 0);
    assert!(!Layout::new((820, 560), 96, true).image_visible());
}

#[test]
fn pointer_anchor_and_pan_never_reveal_space_beyond_the_edges() {
    let area = RECT {
        left: 42,
        top: 60,
        right: 842,
        bottom: 660,
    };
    let source = View {
        area,
        width: 1600,
        height: 1200,
    };
    let p = POINT { x: 742, y: 410 };
    let zoomed = source.adjust(Zoom::Fit, 2., Some(p));
    let r = source.image(zoomed);
    assert_eq!(source.scale(zoomed), 1.);
    assert_eq!((p.x - r.left, p.y - r.top), (1400, 700));
    let left = source.pan(zoomed, i32::MAX, i32::MAX);
    let r = source.image(left);
    assert_eq!((r.left, r.top), (area.left, area.top));
    let right = source.pan(left, i32::MIN, i32::MIN);
    let r = source.image(right);
    assert_eq!((r.right, r.bottom), (area.right, area.bottom));
    let max = source.adjust(zoomed, 1e9, None);
    assert_eq!(source.scale(max), 16.);
    let min = source.adjust(zoomed, 1e-9, None);
    assert_eq!(source.scale(min), 0.05);
    assert_eq!(source.image(source.pan(min, 100, -100)), source.image(min));
    assert_eq!(source.pan(Zoom::Fit, 100, 100), Zoom::Fit);
}
