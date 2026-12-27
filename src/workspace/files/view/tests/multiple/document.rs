use super::{
    picture::{canvas, choose, finish},
    *,
};
use crate::workspace::controls::picture::Zoom;

/// Three empty pages, A4 and two wide ones.
pub(super) const PAGES: &str = "%PDF-1.7
1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj
2 0 obj << /Type /Pages /Kids [3 0 R 4 0 R 5 0 R] /Count 3 >> endobj
3 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] >> endobj
4 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 800 400] >> endobj
5 0 obj << /Type /Page /Parent 2 0 R /MediaBox [0 0 800 400] >> endobj
trailer << /Size 6 /Root 1 0 R >>
%%EOF
";

fn turned(f: &mut Files, win: &Window, page: u32) {
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    while canvas(f).page.get().map(|p| p.0) != Some(page) {
        assert!(Instant::now() < deadline, "the page did not turn");
        f.ready(win);
        std::thread::yield_now();
    }
}

#[test]
fn a_text_shows_its_encoding_and_a_guess_can_be_corrected() -> Result<()> {
    use new_win::files::Encoding;
    let (sample, win, mut f) = Sample::open("text-card")?;
    let path = sample.0.join("d.log");
    fs::write(&path, "# {\\rtf1 A}\r\nЖ\r\n")?;
    fs::write(sample.0.join("e.txt"), b"\xf0\xd2\xc9\xd7\xc5\xd4")?;
    fs::write(sample.0.join("f.txt"), "")?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    choose(&mut f, &win, "d.log");
    f.preview(&win);
    finish(&mut f, &win);
    assert_eq!(win.value(PREVIEW), "# {\\rtf1 A}\r\nЖ\r\n");
    assert_eq!(canvas(&f).brief(), "UTF-8");
    let card = canvas(&f).layout.get();
    let [x, y, w, h] = win.placed(PREVIEW).unwrap();
    // The bar of Windows is outside the visible part.
    let w = w - controls::list_extra(win.child(PREVIEW)) * 96 / win.dpi() as i32;
    assert!(x > card.x && y > card.y && x + w < card.x + card.width - card.side);
    assert!(y + h <= card.y + card.height - 46 && win.tab_stop(PIC_OPEN));
    assert!(!win.tab_stop(PIC_CODE) && win.value(PIC_FIT).contains("100%\n"));
    f.key(&win, VK_RIGHT, PREVIEW);
    finish(&mut f, &win);
    assert!(win.tab_stop(PIC_CODE) && canvas(&f).brief().contains("guess"));
    f.read_as(&win, Encoding::Page(21866));
    assert_eq!(win.value(PREVIEW), "Привет");
    assert_eq!(canvas(&f).brief(), "KOI8-U (chosen)");
    win.resize_hidden(640, 420)?;
    f.layout(&win);
    assert!(win.tab_stop(PREVIEW));
    f.event(&win, Event::Button(PIC_DETAILS))?;
    assert!(!win.tab_stop(PREVIEW) && !win.tab_stop(PIC_CODE));
    f.step_preview(&win, true);
    finish(&mut f, &win);
    assert!(!canvas(&f).text() && !win.tab_stop(PREVIEW));
    assert!(win.value(PICTURE).contains("empty"));
    f.key(&win, VK_ESCAPE, PICTURE);
    assert!(f.preview.is_none() && win.value(PREVIEW).is_empty());
    Ok(())
}

#[test]
fn an_archive_shows_its_names_and_other_files_say_why_not() -> Result<()> {
    use new_win::native::archive::{Format, Level, Writer};
    let (sample, win, mut f) = Sample::open("archive-card")?;
    for (name, files) in [("d.zip", &["x/two.txt", "one.txt"][..]), ("e.zip", &[])] {
        let path = sample.0.join(name);
        let mut zip = Writer::create(&path, Format::Zip, Level::Standard, None).unwrap();
        for file in files {
            zip.add(file, false, 3, None).unwrap();
            zip.write(b"abc").unwrap();
        }
        zip.finish().unwrap();
    }
    fs::write(sample.0.join("f.7z"), "not an archive")?;
    fs::write(sample.0.join("g.exe"), b"MZ\0\0")?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    choose(&mut f, &win, "d.zip");
    f.preview(&win);
    finish(&mut f, &win);
    let shown = win.value(PREVIEW);
    let names: Vec<_> = shown.split_whitespace().collect();
    assert_eq!(names, ["3", "B", "one.txt", "3", "B", "x\\two.txt"]);
    assert_eq!(canvas(&f).brief(), "2");
    for words in ["archive is empty", "damaged", "not a text file"] {
        f.step_preview(&win, true);
        finish(&mut f, &win);
        assert!(!canvas(&f).text() && !win.tab_stop(PREVIEW));
        let said = win.value(PICTURE);
        assert!(said.contains(words), "{said}");
    }
    Ok(())
}

#[test]
fn every_column_of_a_wide_sheet_is_on_the_page() -> Result<()> {
    use controls::reader::{self, Look};
    use windows::Win32::{
        Foundation::POINT,
        UI::Controls::{EM_POSFROMCHAR, EM_SETSEL},
    };
    let (_sample, win, _f) = Sample::open("wide-sheet")?;
    let field = win.child(PREVIEW);
    // The last row makes the columns wider than most of their values.
    let cells: Vec<_> = (1000..1040).map(|n| n.to_string()).collect();
    let sheet = format!("{}\n{}", cells.join("\t"), ["123456"; 40].join("\t"));
    let place = |at: usize| {
        let mut place = POINT::default();
        controls::send(field, EM_POSFROMCHAR, &raw mut place as usize, at as isize);
        place
    };
    for width in (300..900).step_by(20) {
        win.place(PREVIEW, 0, 0, width, 600);
        reader::show(field, &sheet, Look::Table);
        let shown = win.value(PREVIEW);

        let mut before = POINT::default();
        for cell in &cells {
            let at = shown.find(cell.as_str()).unwrap();
            let (from, to) = (place(at), place(at + 3));
            // Whole, inside of the page and apart from the one before it.
            let right = (width - 10) * win.dpi() as i32 / 96;
            assert!(from.y == to.y && to.x < right, "{width}: {cell} {to:?}");
            let apart = from.y > before.y || from.x >= before.x + 12;
            assert!(apart, "{width}: {cell} {from:?}");
            before = to;
        }
    }
    // A copy has only what is in the sheet.
    controls::send(field, EM_SETSEL, 0, -1);
    assert_eq!(
        reader::selected(field).trim_end(),
        sheet.replace('\n', "\r\n")
    );
    Ok(())
}

#[test]
fn words_are_found_in_a_text_and_its_letters_can_grow() -> Result<()> {
    let (sample, win, mut f) = Sample::open("text-find")?;
    fs::write(
        sample.0.join("d.txt"),
        "One Орбіта\r\ntwo\r\none more ОРБІТА\r\n",
    )?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    choose(&mut f, &win, "d.txt");
    f.preview(&win);
    finish(&mut f, &win);
    let press = |f: &mut Files, key, id, ctrl, shift| {
        let mods = Modifiers {
            ctrl,
            shift,
            ..Default::default()
        };
        f.key_with_modifiers(&win, key, id, mods)
    };
    let chosen = || controls::reader::selected(win.child(PREVIEW));
    assert!(!win.tab_stop(PIC_AFTER) && canvas(&f).matches.get().is_none());
    assert!(press(&mut f, VK_F, PREVIEW, true, false));
    let find = |f: &mut Files, words: &str| {
        win.text(PIC_FIND, words);
        f.event(&win, Event::Change(PIC_FIND))
    };
    find(&mut f, "орбіта")?;
    assert_eq!(canvas(&f).matches.get(), Some((1, 2)));
    assert_eq!(chosen(), "Орбіта");
    assert!(win.tab_stop(PIC_BEFORE) && win.tab_stop(PIC_AFTER));
    press(&mut f, VK_RETURN, PIC_FIND, false, false);
    assert_eq!(
        (canvas(&f).matches.get(), chosen()),
        (Some((2, 2)), "ОРБІТА".into())
    );
    // After the last one comes the first, and back.
    press(&mut f, VK_F3, PREVIEW, false, false);
    assert_eq!(canvas(&f).matches.get(), Some((1, 2)));
    press(&mut f, VK_F3, PREVIEW, false, true);
    assert_eq!(canvas(&f).matches.get(), Some((2, 2)));
    find(&mut f, "немає")?;
    assert_eq!(canvas(&f).matches.get(), Some((0, 0)));
    assert!(chosen().is_empty() && !win.tab_stop(PIC_AFTER));
    // The first Escape clears the field, the text itself never changes.
    press(&mut f, VK_ESCAPE, PIC_FIND, false, false);
    assert!(f.preview.is_some() && win.value(PIC_FIND).is_empty());
    assert!(canvas(&f).matches.get().is_none());
    assert!(win.value(PREVIEW).starts_with("One Орбіта\r\ntwo"));
    for (id, shown) in [(PIC_PLUS, "110%"), (PIC_FIT, "100%"), (PIC_MINUS, "90%")] {
        f.event(&win, Event::Button(id))?;
        assert!(win.value(PIC_FIT).contains(&format!("{shown}\n")));
    }
    // Letters typed into the field belong to it.
    assert!(!press(&mut f, VK_SPACE, PIC_FIND, false, false));
    find(&mut f, "two")?;
    press(&mut f, VK_ESCAPE, PIC_FIND, false, false);
    press(&mut f, VK_ESCAPE, PIC_FIND, false, false);
    assert!(f.preview.is_none());
    Ok(())
}

#[test]
fn a_document_turns_pages_and_a_broken_one_says_so() -> Result<()> {
    let (sample, win, mut f) = Sample::open("document")?;
    let path = sample.0.join("d.pdf");
    fs::write(&path, PAGES)?;
    fs::write(sample.0.join("e.pdf"), "%PDF-1.7")?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    choose(&mut f, &win, "d.pdf");
    f.preview(&win);
    finish(&mut f, &win);
    assert_eq!(canvas(&f).page.get(), Some((0, 3)));
    assert_eq!(win.value(PIC_PAGE), "1");
    assert!(win.value(PICTURE).contains("Page 1 of 3"));
    let press = |f: &mut Files, key, id| {
        f.key_with_modifiers(&win, key, id, Modifiers::default());
    };
    // Only the last of several requests has to arrive.
    press(&mut f, VK_NEXT, PICTURE);
    press(&mut f, VK_NEXT, PICTURE);
    press(&mut f, VK_NEXT, PICTURE);
    assert_eq!(win.value(PIC_PAGE), "3");
    turned(&mut f, &win, 2);
    assert_eq!(canvas(&f).view().width, 1067);
    f.event(&win, Event::Button(PIC_FIT))?;
    press(&mut f, VK_HOME, PICTURE);
    turned(&mut f, &win, 0);
    assert_ne!(canvas(&f).zoom.get(), Zoom::Fit);
    for (typed, shown) in [("2", "2"), ("0", "2"), ("x", "2"), ("99", "3")] {
        win.text(PIC_PAGE, typed);
        press(&mut f, VK_RETURN, PIC_PAGE);
        assert_eq!(win.value(PIC_PAGE), shown, "typed {typed}");
    }
    turned(&mut f, &win, 2);
    // Another version of the file does not mix its pages in.
    fs::write(&path, format!("{PAGES}%"))?;
    press(&mut f, VK_PRIOR, PICTURE);
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    while canvas(&f).notice.get().is_none() {
        assert!(Instant::now() < deadline);
        f.ready(&win);
    }
    assert_eq!(canvas(&f).page.get(), Some((2, 3)));
    assert_eq!(win.value(PIC_PAGE), "3");
    // Nothing keeps the file, not even while its page is on show.
    fs::remove_file(&path)?;
    f.step_preview(&win, true);
    finish(&mut f, &win);
    assert!(!canvas(&f).shown());
    assert!(win.value(PICTURE).contains("could not read"));
    assert!(win.tab_stop(PIC_OPEN) && !win.tab_stop(PIC_PAGE) && !win.tab_stop(PIC_FIT));
    Ok(())
}

/// The field counts its lines only for a window that is shown.
#[test]
fn a_long_text_opens_with_its_scroll_bar() {
    use windows::Win32::UI::WindowsAndMessaging::{
        GW_CHILD, GWL_STYLE, GetWindow, GetWindowLongW, WS_VISIBLE,
    };
    let work = || {
        let (sample, win, mut f) = Sample::open("text-bar").unwrap();
        fs::write(sample.0.join("d.txt"), "a line\n".repeat(200)).unwrap();
        fs::write(sample.0.join("e.txt"), "one line").unwrap();
        f.action(&win, REFRESH);
        complete(&mut f, &win);
        win.unhide();
        f.layout(&win);
        win.finish_page();
        let bar = || unsafe {
            let bar = GetWindow(win.child(PREVIEW), GW_CHILD).unwrap();
            GetWindowLongW(bar, GWL_STYLE) as u32 & WS_VISIBLE.0 != 0
        };
        choose(&mut f, &win, "d.txt");
        f.preview(&win);
        finish(&mut f, &win);
        win.finish_page();
        assert!(canvas(&f).text() && bar());
        f.step_preview(&win, true);
        finish(&mut f, &win);
        win.finish_page();
        assert_eq!(win.value(PREVIEW), "one line");
        assert!(!bar());
    };
    std::thread::spawn(move || crate::message::tests::unseen(work))
        .join()
        .unwrap();
}

/// The first line or two of a field as it draws them.
fn picture(win: &Window, id: u16) -> Vec<u32> {
    use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, PRF_CLIENT, WM_PRINTCLIENT};
    let field = win.child(id);
    let mut client = windows::Win32::Foundation::RECT::default();
    unsafe { GetClientRect(field, &mut client).unwrap() };
    let surface = crate::surface::Surface::new(client.right, client.bottom).unwrap();
    let dc = surface.destination().0 as usize;
    controls::send(field, WM_PRINTCLIENT, dc, PRF_CLIENT as isize);
    let (w, h) = (client.right.min(win.px(200)), client.bottom.min(win.px(60)));
    let points = (0..h).flat_map(|y| (0..w).map(move |x| (x, y)));
    points
        .map(|(x, y)| surface.sample(x, y) & 0xffffff)
        .collect()
}

#[test]
fn a_field_shows_the_letters_that_a_name_has() -> Result<()> {
    let (_sample, win, _f) = Sample::open("letters")?;
    let shown = |words: &str| {
        win.text(FIND, words);
        picture(&win, FIND)
    };
    assert_ne!(shown("1920x1080"), shown("1920 1080"));
    assert_ne!(shown("1920x1080"), shown("1920\u{d7}1080"));
    Ok(())
}

#[test]
fn chosen_text_shows_also_while_the_words_to_find_are_typed() -> Result<()> {
    let (sample, win, mut f) = Sample::open("text-chosen")?;
    fs::write(sample.0.join("d.txt"), "one line\r\nanother line\r\n")?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    choose(&mut f, &win, "d.txt");
    f.preview(&win);
    finish(&mut f, &win);
    let field = win.child(PREVIEW);
    let picture = || picture(&win, PREVIEW);
    let changed = |a: &[u32], b: &[u32]| a.iter().zip(b).filter(|(a, b)| a != b).count();
    let plain = picture();
    controls::send(field, EM_SETSEL, 0, 8);
    assert!(changed(&plain, &picture()) > 100, "the choice is not drawn");
    // The field for the words takes the keyboard and gives it back.
    win.focus(PIC_FIND);
    assert!(changed(&plain, &picture()) > 100, "gone with the keyboard");
    // So the keys to copy have to take it, wherever the keyboard is.
    assert!(f.text_chosen(&win));
    controls::send(field, EM_SETSEL, 0, 0);
    assert_eq!(changed(&plain, &picture()), 0);
    assert!(!f.text_chosen(&win));
    Ok(())
}

/// The field moves only when it is shown.
#[test]
fn a_long_text_stays_where_it_was_read() {
    use windows::Win32::UI::{
        Controls::RichEdit::{
            CFM_BACKCOLOR, CHARFORMAT2W, CHARRANGE, EM_EXGETSEL, EM_EXSETSEL, EM_GETCHARFORMAT,
        },
        Controls::{EM_GETFIRSTVISIBLELINE, EM_GETLINECOUNT, EM_LINESCROLL},
        WindowsAndMessaging::WM_KEYDOWN,
    };
    let work = || {
        let (sample, win, mut f) = Sample::open("text-place").unwrap();
        let line = |n| {
            if n % 1500 == 1400 {
                "a pear\n"
            } else {
                "a line\n"
            }
        };
        fs::write(
            sample.0.join("d.txt"),
            (0..5000).map(line).collect::<String>(),
        )
        .unwrap();
        f.action(&win, REFRESH);
        complete(&mut f, &win);
        win.unhide();
        f.layout(&win);
        win.finish_page();
        choose(&mut f, &win, "d.txt");
        f.preview(&win);
        finish(&mut f, &win);
        win.finish_page();
        let field = win.child(PREVIEW);
        // The field counts the lines of a long text little by little.
        assert!(controls::send(field, EM_GETLINECOUNT, 0, 0) >= 5000);
        let first = || controls::send(field, EM_GETFIRSTVISIBLELINE, 0, 0);
        let find = |f: &mut Files, words: &str| {
            win.text(PIC_FIND, words);
            f.event(&win, Event::Change(PIC_FIND)).unwrap();
        };
        win.focus(PIC_FIND);
        find(&mut f, "pear");
        assert_eq!(canvas(&f).matches.get(), Some((1, 3)));
        for _ in 0..2 {
            f.key_with_modifiers(&win, VK_RETURN, PIC_FIND, Modifiers::default());
        }
        let found = first();
        assert!((4300..=4400).contains(&found), "line {found}");
        find(&mut f, "pears");
        assert_eq!((canvas(&f).matches.get(), first()), (Some((0, 0)), found));
        find(&mut f, "pear");
        f.key_with_modifiers(&win, VK_END, PIC_FIND, Modifiers::default());
        let back = first();
        f.key_with_modifiers(&win, VK_ESCAPE, PIC_FIND, Modifiers::default());
        assert_eq!((canvas(&f).matches.get(), first()), (None, back));
        // The keyboard goes on from there and not from the start of the text.
        win.focus(PREVIEW);
        controls::send(field, WM_KEYDOWN, VK_DOWN.0.into(), 0);
        assert!((back..=back + 1).contains(&first()), "line {}", first());
        win.focus(PIC_FIND);
        // Windows changes a colour while a piece is chosen and words are marked.
        find(&mut f, "pear");
        let piece = CHARRANGE {
            cpMin: 7 * 1400 + 2,
            cpMax: 7 * 1400 + 6,
        };
        controls::send(field, EM_EXSETSEL, 0, &raw const piece as isize);
        controls::send(field, EM_LINESCROLL, 0, 2000 - first());
        let read = first();
        controls::reader::restyle(field);
        assert_eq!(first(), read);
        // Larger letters break and place the lines in another way.
        for _ in 0..3 {
            f.event(&win, Event::Button(PIC_PLUS)).unwrap();
        }
        controls::send(field, EM_LINESCROLL, 0, 2000 - first());
        controls::reader::restyle(field);
        f.layout(&win);
        assert_eq!(first(), 2000);
        // Several changes come at once, and the page is held after the first.
        win.turn_page();
        controls::reader::restyle(field);
        f.layout(&win);
        win.finish_page();
        assert_eq!(first(), 2000, "held");
        let mut now = CHARRANGE::default();
        controls::send(field, EM_EXGETSEL, 0, &raw mut now as isize);
        assert_eq!((now.cpMin, now.cpMax), (piece.cpMin, piece.cpMax));
        let mut look = CHARFORMAT2W::default();
        look.Base.cbSize = size_of::<CHARFORMAT2W>() as u32;
        controls::send(field, EM_GETCHARFORMAT, 1, &raw mut look as isize);
        assert!(look.Base.dwMask.contains(CFM_BACKCOLOR) && look.crBackColor.0 == 0x7a3f4a);
    };
    std::thread::spawn(move || crate::message::tests::unseen(work))
        .join()
        .unwrap();
}

#[test]
fn a_page_in_the_field_has_its_links_where_they_are_told() -> Result<()> {
    use controls::reader::{self, Look};
    use windows::Win32::UI::Controls::EM_SETSEL;
    let (sample, win, mut f) = Sample::open("page")?;
    let field = win.child(PREVIEW);
    let text = include_str!("../../../../controls/reader/page.md");
    fs::write(sample.0.join("d.md"), text)?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    choose(&mut f, &win, "d.md");
    f.preview(&win);
    finish(&mut f, &win);
    assert!(win.value(PREVIEW).contains("Дорожній щоденник"));
    win.place(PREVIEW, 0, 0, 800, 600);
    // The words of a link are exactly where the page says, after tables and
    // code too, whatever the width.
    let text = format!("{text}\n\n[after all](#end)\n");
    reader::show(field, &text, Look::Page);
    for (width, zoom) in [(320, 100), (800, 100), (800, 200)] {
        win.place(PREVIEW, 0, 0, width, 600);
        reader::enlarge(field, zoom);
        let links = reader::links(field);
        assert!(links.len() == 6, "{links:?}");
        for (range, address) in links {
            controls::send(field, EM_SETSEL, range.start as usize, range.end as isize);
            let words = match address.as_str() {
                "https://example.com/build" => "збірка успішна",
                "LICENSE" => "ліцензія MIT",
                "docs/guide.md" => "посібнику",
                "https://example.com" => "https://example.com",
                "#команди" => "Команди",
                "#end" => "after all",
                other => panic!("{other}"),
            };
            assert_eq!(reader::selected(field), words, "{address}");
            assert_eq!(
                reader::link_chosen(field).as_deref(),
                Some(address.as_str())
            );
        }
    }
    Ok(())
}

#[test]
fn an_arrow_moves_a_text_at_once_and_stops_at_both_ends() -> Result<()> {
    use controls::reader::{self, Look};
    use windows::Win32::UI::{
        Controls::RichEdit::EM_GETSCROLLPOS, WindowsAndMessaging::WM_KEYDOWN,
    };
    let (_sample, win, _f) = Sample::open("arrows")?;
    let field = win.child(PREVIEW);
    win.place(PREVIEW, 0, 0, 500, 300);
    let text: Vec<_> = (1..=60).map(|n| format!("Line {n}\n\n")).collect();
    for look in [Look::Page, Look::Lines] {
        reader::show(field, &text.concat(), look);
        let state = || {
            let (mut top, mut at, mut caret) = (POINT::default(), POINT::default(), 0u32);
            send(field, EM_GETSCROLLPOS, 0, &raw mut top as isize);
            send(field, EM_GETSEL, 0, &raw mut caret as isize);
            send(field, EM_POSFROMCHAR, &raw mut at as usize, caret as isize);
            (top.y, at.y)
        };
        let press = |key: VIRTUAL_KEY| {
            send(field, WM_KEYDOWN, key.0.into(), 1);
            state()
        };
        let (mut top, high) = state();
        for n in 0..10 {
            let next = press(VK_DOWN);
            assert!(next.0 > top && (next.1 - high).abs() <= 3, "{n} {next:?}");
            top = next.0;
        }
        // The wheel took the text away. The keyboard goes on from there.
        send(field, EM_LINESCROLL, 0, 30);
        let away = state().0;
        let near = press(VK_DOWN);
        assert!(near.0 > away && near.0 < away + 60 && near.1 >= 0);
        for _ in 0..200 {
            press(VK_DOWN);
        }
        let end = state();
        assert!(end.1 > 200 && press(VK_DOWN) == end, "{end:?}");
        assert!(press(VK_UP).0 < end.0);
        for _ in 0..200 {
            press(VK_UP);
        }
        assert_eq!(state(), (0, high));
        if look == Look::Page {
            assert_eq!(press(VK_END).0, end.0);
            assert_eq!(press(VK_HOME), (0, high));
        }
    }
    Ok(())
}
