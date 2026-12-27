//! Draws the panels that no button of the bar opens, to look at them. Nothing
//! appears on the screen.
use super::*;
use crate::{
    clipboard::list::{Content, Picture},
    surface::Surface as Image,
};
use new_win::native::local::image;

/// A picture with a window on a colourful ground, as a PNG file.
fn screen() -> Picture {
    let (w, h) = (960u32, 540u32);
    let inside = |x: u32, y: u32| (180..780).contains(&x) && (90..450).contains(&y);
    let pixel = |x: u32, y: u32| match inside(x, y) {
        true if y < 120 => 0xff2b2b2b,
        true => 0xfff4f4f4 - (x / 40 % 2) * 0x080808,
        false => 0xff000000 | (40 + x / 8) << 16 | (60 + y / 6) << 8 | 170,
    };
    let rows = (0..h).rev().flat_map(|y| (0..w).map(move |x| (x, y)));
    let mut dib = Vec::new();
    for number in [40, w, h, 1 | 32 << 16, 0, w * h * 4, 0, 0, 0, 0] {
        dib.extend(number.to_le_bytes());
    }
    dib.extend(rows.flat_map(|(x, y)| pixel(x, y).to_le_bytes()));
    let png: std::sync::Arc<[u8]> = image::png(&dib).unwrap().into();
    let small = image::of_png(&png, 96).ok().map(Into::into);
    Picture {
        png,
        size: (w, h),
        small,
    }
}

fn keep(panel: &flyout::Panel, folder: &std::path::Path, name: &str) {
    let mut r = RECT::default();
    unsafe { GetClientRect(panel.hwnd, &mut r) }.unwrap();
    let image = Image::new(r.right, r.bottom).unwrap();
    let dc = WPARAM(image.destination().0 as usize);
    unsafe { SendMessageW(panel.hwnd, WM_PRINTCLIENT, Some(dc), None) };
    let (pixels, w, h) = image.pixels();
    let size = w * h * 4;
    let mut file = b"BM".to_vec();
    for number in [
        54 + size,
        0,
        54,
        40,
        w,
        h.wrapping_neg(),
        1 | 32 << 16,
        0,
        size,
        0,
        0,
        0,
        0,
    ] {
        file.extend(number.to_le_bytes());
    }
    file.extend(pixels.iter().flat_map(|pixel| pixel.to_le_bytes()));
    std::fs::write(folder.join(format!("{name}.bmp")), file).unwrap();
}

#[test]
#[ignore = "draws pictures into the folder NEW_WIN_TEST_LOOK"]
fn panels() -> Result<()> {
    let folder = std::path::PathBuf::from(std::env::var_os("NEW_WIN_TEST_LOOK").unwrap());
    let mut win = Window::isolated(Surface::Bar)?;
    let mut bar = Bar::build(&mut win, None, Writers::new())?;
    win.resize_hidden(1920, 48)?;
    win.bounds.set(RECT {
        right: 1920,
        bottom: 1080,
        ..Default::default()
    });
    bar.layout(&win);
    let show = |bar: &Bar, name: &str| keep(bar.panel().unwrap(), &folder, name);
    let text = |text: &str| Content::Text(text.into(), Vec::new());
    let picture = screen();
    for content in [
        text("Зустріч о 15:30 у четвер, взяти звіт і таблицю за листопад"),
        Content::files(vec![
            r"C:\Work\Кошторис.xlsx".into(),
            r"C:\Work\b.txt".into(),
        ]),
        text("#8a7cff"),
        text("https://github.com/fursonek/smooth"),
        Content::Picture(picture.clone()),
        text("cargo test --offline --locked"),
    ] {
        bar.copies.list.add(content);
    }
    bar.copies_panel(&win)?;
    show(&bar, "copies");
    bar.hide_panel(&win);

    bar.shot_panel(&win, shot::Taken::new(&picture).unwrap(), None);
    show(&bar, "shot");
    bar.shot_saved(&win, true);
    show(&bar, "shot-saved");
    bar.hide_panel(&win);

    for (name, percent, muted) in [("volume", 62, false), ("volume-muted", 30, true)] {
        bar.show_volume(&win, &loud::tests::speakers(percent, muted));
        keep(&bar.loud.as_ref().unwrap().panel, &folder, name);
    }
    bar.volume_leaves(&win);

    win.test_bar_options(new_win::taskbar::Options {
        cpu: true,
        gpu: true,
        memory: true,
        network: true,
        ..Default::default()
    });
    bar.layout(&win);
    bar.loads = loads::tests::at_work();
    let programs = [
        ("Blender 5.0", 214, 6100),
        ("Firefox", 63, 2900),
        ("Visual Studio Code", 8, 1200),
        ("Explorer", 2, 90),
    ];
    for role in Role::WIDGETS {
        assert!(bar.show_minute(&win, status::id(role)));
        if matches!(role, Role::Cpu | Role::Memory) {
            bar.minute_ready(&win, minute::tests::answer(role, &programs));
        }
        bar.draw_minute(&win);
        let name = format!("minute-{}", status::id(role));
        bar.minute_kept(|panel| keep(panel, &folder, &name));
    }
    bar.dismiss(&win);

    bar.settings_panel(&win)?;
    show(&bar, "settings");
    bar.click(&win, options::WINDOWS)?;
    show(&bar, "displays");
    bar.hide_panel(&win);

    let titles = [
        "Кошторис 2027 - Excel",
        "Документи",
        "smooth: ідеї для панелі та меню - Firefox",
        "Telegram",
        "main.rs - Visual Studio Code",
        "Диспетчер завдань",
    ];
    let windows = titles.iter().enumerate().map(|(n, title)| Task {
        target: Target::capture(win.child([CLOCK, AUDIO, START, NETWORK, LANGUAGE, STATUS][n]))
            .unwrap(),
        app: match n {
            1 => AppKey::Files,
            5 => AppKey::Manager,
            _ => AppKey::Image(format!(r"C:\new_win-test\{n}.exe").into()),
        },
        title: (*title).into(),
        active: n == 0,
    });
    bar.look_at_windows(&win, windows.collect());
    show(&bar, "windows");
    bar.windows_key(&win, VK_RIGHT, false);
    bar.hide_panel(&win);
    Ok(())
}
