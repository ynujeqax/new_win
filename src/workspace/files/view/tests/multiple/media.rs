use super::{
    gallery::drain,
    picture::{canvas, choose, finish},
    *,
};
use crate::workspace::controls::{self, picture::Player};
use new_win::native::archive::{Format, Level, Writer};
use std::time::Duration;
use windows::Win32::{
    Foundation::{POINT, WPARAM},
    Graphics::Gdi::ClientToScreen,
    System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, SetThreadExecutionState},
    UI::WindowsAndMessaging::{MSG, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP},
};

#[path = "../../../../../../tests/fixtures/media.rs"]
pub(super) mod samples;

fn player(f: &Files) -> &Player {
    canvas(f).player.get().expect("no player")
}

fn until(f: &mut Files, win: &Window, what: &str, ready: impl Fn(&Files) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while !ready(f) {
        assert!(Instant::now() < deadline, "{what}");
        f.ready(win);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn show(f: &mut Files, win: &Window, name: &str) {
    choose(f, win, name);
    f.preview(win);
    finish(f, win);
}

#[test]
fn a_sound_is_played_with_the_keyboard_and_closed_with_the_preview() -> Result<()> {
    let (sample, win, mut f) = Sample::open("sound")?;
    let path = sample.0.join("d.wav");
    fs::write(&path, samples::wav(20))?;
    fs::write(sample.0.join("e.mp3"), "no sound here")?;
    fs::write(sample.0.join("f.wav"), samples::wav(2))?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    show(&mut f, &win, "d.wav");
    player(&f).media.mute(true)?;
    let press = |f: &mut Files, key, id, ctrl| {
        let mods = Modifiers {
            ctrl,
            ..Default::default()
        };
        f.key_with_modifiers(&win, key, id, mods)
    };
    for id in [PIC_TRACK, PIC_BACK, PIC_PLAY, PIC_AHEAD, PIC_SOUND] {
        assert!(win.placed(id).is_some() || win.tab_stop(id), "{id}");
    }
    assert!(!win.tab_stop(PIC_FULL) && !win.tab_stop(PIC_FIT) && !win.tab_stop(PIC_PAGE));
    assert!(win.value(PIC_PLAY).starts_with("Play "));
    assert_eq!(win.value(PIC_TRACK), "Position 0:00 / 0:20");
    until(&mut f, &win, "bars", |f| {
        !player(f).bars.borrow().is_empty()
    });
    press(&mut f, VK_SPACE, PICTURE, false);
    until(&mut f, &win, "playing", |f| player(f).playing.get());
    assert!(win.value(PIC_PLAY).starts_with("Pause "));
    press(&mut f, VK_SPACE, PIC_TRACK, false);
    until(&mut f, &win, "paused", |f| !player(f).playing.get());
    press(&mut f, VK_RIGHT, PICTURE, true);
    let past = |f: &Files, s| player(f).media.position() >= Duration::from_secs(s);
    until(&mut f, &win, "forward", |f| past(f, 5));
    press(&mut f, VK_HOME, PIC_TRACK, false);
    until(&mut f, &win, "start", |f| !past(f, 1));
    press(&mut f, VK_RIGHT, PIC_TRACK, false);
    until(&mut f, &win, "track", |f| past(f, 5));
    // Volume keys end the silence, so the player is paused here.
    press(&mut f, VK_DOWN, PICTURE, false);
    assert_eq!(win.value(PIC_SOUND), "Volume 95%    M");
    press(&mut f, VK_M, PICTURE, false);
    assert_eq!(win.value(PIC_SOUND), "Volume 0%    M");
    // Neither renaming nor removing waits for the player.
    let moved = sample.0.join("moved.wav");
    fs::rename(&path, &moved)?;
    fs::remove_file(moved)?;
    press(&mut f, VK_ESCAPE, PIC_PLAY, false);
    assert!(f.preview.is_none());
    show(&mut f, &win, "e.mp3");
    assert!(canvas(&f).player.get().is_none());
    assert!(win.value(PICTURE).contains("cannot play this file"));
    assert!(win.tab_stop(PIC_OPEN) && !win.tab_stop(PIC_PLAY));
    f.key_with_modifiers(&win, VK_ESCAPE, PICTURE, Modifiers::default());
    // The next one is as loud as this one was, and as silent.
    show(&mut f, &win, "f.wav");
    assert_eq!(win.value(PIC_SOUND), "Volume 0%    M");
    f.key_with_modifiers(&win, VK_M, PICTURE, Modifiers::default());
    assert_eq!(win.value(PIC_SOUND), "Volume 95%    M");
    Ok(())
}

#[test]
fn a_video_of_unknown_length_and_picture_says_so_and_plays_its_sound() -> Result<()> {
    let (sample, win, mut f) = Sample::open("unseen")?;
    fs::write(sample.0.join("d.mkv"), samples::endless_mkv(true))?;
    fs::write(sample.0.join("e.avi"), samples::strange_avi())?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    show(&mut f, &win, "d.mkv");
    player(&f).media.mute(true)?;
    assert!(win.value(PICTURE).contains("only play its sound"));
    assert_eq!(win.value(PIC_TRACK), "Position 0:00 / —");
    // There is nowhere to move, but it plays.
    assert!(!win.tab_stop(PIC_TRACK) && win.tab_stop(PIC_PLAY));
    f.key_with_modifiers(&win, VK_SPACE, PICTURE, Modifiers::default());
    until(&mut f, &win, "playing", |f| {
        player(f).media.position() > Duration::from_millis(200)
    });
    // Without any sound the file only has its details.
    f.key_with_modifiers(&win, VK_ESCAPE, PICTURE, Modifiers::default());
    show(&mut f, &win, "e.avi");
    assert!(canvas(&f).player.get().is_none());
    assert!(win.value(PICTURE).contains("cannot play this file"));
    assert!(win.tab_stop(PIC_OPEN));
    fs::remove_file(sample.0.join("e.avi"))?;
    Ok(())
}

#[test]
fn a_sound_shows_the_picture_of_its_album_in_the_gallery_and_the_player() -> Result<()> {
    let (sample, win, mut f) = Sample::open("album")?;
    let art = samples::square(200, [255, 0, 0]);
    fs::write(sample.0.join("d.mp3"), samples::album(&[], &art))?;
    fs::write(sample.0.join("e.mp3"), samples::mp3(&[]))?;
    fs::write(sample.0.join("f.avi"), samples::avi(64, 48, 20))?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    let shown = |f: &Files, name: &str| {
        let view = &f.pane().view;
        let row = (0..view.len()).find(|&n| view.entry(n).unwrap().name == *name);
        view.cover(row.unwrap()).is_some()
    };
    drain(&mut f, &win);
    assert!(!shown(&f, "d.mp3"));
    f.switch_view(&win, true);
    f.event(&win, Event::GalleryViewport)?;
    drain(&mut f, &win);
    assert!(shown(&f, "d.mp3") && !shown(&f, "e.mp3"));
    // A video has a picture of its own.
    assert!(shown(&f, "f.avi"));
    // The list names the sounds with their sign.
    f.switch_view(&win, false);
    assert!(!shown(&f, "d.mp3"));
    show(&mut f, &win, "d.mp3");
    assert!(player(&f).art.is_some());
    let place = win.placed(PIC_PLAY);
    f.key_with_modifiers(&win, VK_ESCAPE, PICTURE, Modifiers::default());
    show(&mut f, &win, "e.mp3");
    assert!(player(&f).art.is_none());
    assert_eq!(win.placed(PIC_PLAY), place);
    Ok(())
}

#[test]
fn a_video_fills_the_screen_and_escape_first_leaves_it() -> Result<()> {
    let (sample, win, mut f) = Sample::open("video")?;
    // Long enough not to end by itself while other tests hold the processor.
    fs::write(sample.0.join("d.avi"), samples::avi(64, 48, 400))?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    show(&mut f, &win, "d.avi");
    let size = win.size();
    let drawn = |f: &Files| player(f).media.with_frame(|b| (b.width, b.height));
    until(&mut f, &win, "a picture", |f| drawn(f).is_some());
    let small = drawn(&f).unwrap();
    let press = |f: &mut Files, key, id| {
        f.key_with_modifiers(&win, key, id, Modifiers::default());
    };
    press(&mut f, VK_F, PICTURE);
    assert!(canvas(&f).layout.get().full && win.size() != size);
    assert!(win.value(PIC_FULL).starts_with("Leave full screen"));
    until(&mut f, &win, "a larger picture", |f| {
        drawn(f).is_some_and(|now| now.1 > small.1)
    });
    press(&mut f, VK_SPACE, PICTURE);
    until(&mut f, &win, "playing", |f| player(f).playing.get());
    // Windows tells what this thread has asked for until now.
    let film = ES_CONTINUOUS | ES_DISPLAY_REQUIRED;
    assert_eq!(unsafe { SetThreadExecutionState(film) }, film);
    press(&mut f, VK_ESCAPE, PIC_FULL);
    assert!(!canvas(&f).layout.get().full && f.preview.is_some());
    assert_eq!(win.size(), size);
    assert!(player(&f).playing.get());
    let area = canvas(&f).video_area().unwrap();
    let hwnd = win.child(PICTURE);
    let mut pt = POINT {
        x: (area.left + area.right) / 2,
        y: (area.top + area.bottom) / 2,
    };
    assert!(unsafe { ClientToScreen(hwnd, &mut pt) }.as_bool());
    let click = |f: &mut Files, message, held| {
        let input = MSG {
            hwnd,
            message,
            wParam: WPARAM(held),
            pt,
            ..Default::default()
        };
        f.picture_pointer(&win, PICTURE, &input)
    };
    // A click pauses, and a double click only fills the screen.
    click(&mut f, WM_LBUTTONDOWN, 1);
    click(&mut f, WM_LBUTTONUP, 0);
    until(&mut f, &win, "paused", |f| !player(f).playing.get());
    click(&mut f, WM_LBUTTONDBLCLK, 1);
    until(&mut f, &win, "playing again", |f| player(f).playing.get());
    // They hide by themselves after a while without the mouse.
    f.show_controls(&win, true);
    assert!(win.filled() && !controls::cursor(win.child(PICTURE)));
    f.show_controls(&win, false);
    assert!(controls::cursor(win.child(PICTURE)) && !win.tab_stop(PIC_PLAY));
    press(&mut f, VK_ESCAPE, PICTURE);
    assert!(!win.filled() && !controls::cursor(win.child(PICTURE)));
    press(&mut f, VK_ESCAPE, PICTURE);
    assert!(f.preview.is_none());
    assert_eq!(
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) },
        ES_CONTINUOUS
    );
    Ok(())
}

#[test]
fn a_file_plays_faster_and_the_next_one_as_fast() -> Result<()> {
    let (sample, win, mut f) = Sample::open("speed")?;
    fs::write(sample.0.join("d.wav"), samples::wav(20))?;
    fs::write(sample.0.join("e.avi"), samples::avi(64, 48, 20))?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    show(&mut f, &win, "d.wav");
    assert_eq!(win.value(PIC_SPEED), "Speed 1×    [  ]");
    assert!(!win.tab_stop(PIC_SHOT));
    let press = |f: &mut Files, key| {
        f.key_with_modifiers(&win, key, PICTURE, Modifiers::default());
    };
    let speeds = |f: &Files| (f.speed, player(f).media.speed());
    f.event(&win, Event::Button(PIC_SPEED))?;
    assert_eq!(speeds(&f), (1.25, 1.25));
    for _ in 0..4 {
        press(&mut f, VK_OEM_6);
    }
    assert_eq!(speeds(&f), (2., 2.));
    // After the fastest one the button starts from the slowest.
    f.event(&win, Event::Button(PIC_SPEED))?;
    assert_eq!(speeds(&f), (0.5, 0.5));
    press(&mut f, VK_OEM_4);
    press(&mut f, VK_OEM_6);
    assert_eq!(win.value(PIC_SPEED), "Speed 0.75×    [  ]");
    press(&mut f, VK_ESCAPE);
    show(&mut f, &win, "e.avi");
    assert_eq!(speeds(&f), (0.75, 0.75));
    Ok(())
}

#[test]
fn a_picture_of_a_video_is_chosen_one_by_one_and_saved_beside_it() -> Result<()> {
    let (sample, win, mut f) = Sample::open("shot")?;
    fs::write(sample.0.join("d.avi"), samples::avi(64, 48, 20))?;
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    show(&mut f, &win, "d.avi");
    let drawn = |f: &Files| player(f).media.with_frame(|b| (b.width, b.height));
    until(&mut f, &win, "a picture", |f| drawn(f).is_some());
    let press = |f: &mut Files, key| {
        f.key_with_modifiers(&win, key, PICTURE, Modifiers::default());
    };
    // Ten pictures make a second here.
    let at = |f: &Files, ms| player(f).media.position() == Duration::from_millis(ms);
    for (key, ms) in [
        (VK_OEM_COMMA, 0),
        (VK_OEM_PERIOD, 100),
        (VK_OEM_PERIOD, 200),
        (VK_OEM_COMMA, 100),
    ] {
        press(&mut f, key);
        until(&mut f, &win, "one picture on", |f| at(f, ms));
    }
    let size = drawn(&f);
    for name in ["d 0-00.png", "d 0-00 (2).png"] {
        press(&mut f, VK_S);
        until(&mut f, &win, "saved", |_| {
            win.value(PIC_SHOT).starts_with("The picture is saved")
        });
        let file = fs::read(sample.0.join(name))?;
        assert_eq!(file[16..24], [0, 0, 0, 64, 0, 0, 0, 48]);
        f.event(&win, Event::Timer(COPIED_TIMER))?;
        assert!(win.value(PIC_SHOT).starts_with("Save this picture"));
    }
    assert_eq!(drawn(&f), size);
    press(&mut f, VK_ESCAPE);
    assert_eq!(fs::read_dir(&sample.0)?.count(), 7);
    Ok(())
}

#[test]
fn details_describe_sounds_videos_and_documents_without_a_preview() -> Result<()> {
    let (sample, win, mut f) = Sample::open("about")?;
    fs::write(sample.0.join("d.wav"), samples::wav(20))?;
    fs::write(sample.0.join("e.avi"), samples::avi(64, 48, 40))?;
    fs::write(sample.0.join("f.pdf"), document::PAGES)?;
    fs::write(sample.0.join("g.mp3"), "no sound here")?;
    let tags = [(b"TIT2", "Night"), (b"TPE1", "Orbit"), (b"TALB", "Tone")];
    let art = samples::square(200, [255, 0, 0]);
    fs::write(sample.0.join("l.mp3"), samples::album(&tags, &art))?;
    fs::write(sample.0.join("h.md"), "one\r\ntwo\r\n")?;
    fs::write(sample.0.join("i.nw-unknown-type"), "data")?;
    fs::write(sample.0.join("k.zip"), "not an archive")?;
    let packed = sample.0.join("j.zip");
    let mut zip = Writer::create(&packed, Format::Zip, Level::Standard, None).unwrap();
    for name in ["one.txt", "two.txt"] {
        zip.add(name, false, 1500, None).unwrap();
        zip.write(&[b'a'; 1500]).unwrap();
    }
    zip.finish().unwrap();
    f.action(&win, REFRESH);
    complete(&mut f, &win);
    let shown = |win: &Window| {
        [DETAIL_PIXELS, DETAIL_PROFILE, DETAIL_DEPTH, DETAIL_DENSITY].map(|id| win.value(id))
    };
    let about = |f: &mut Files, name: &str| -> Result<[String; 4]> {
        choose(f, &win, name);
        f.event(&win, Event::GalleryViewport)?;
        assert_eq!(win.value(DETAIL_PIXELS), "Reading…");
        f.event(&win, Event::Timer(ABOUT_TIMER))?;
        until(f, &win, name, |_| win.value(DETAIL_PIXELS) != "Reading…");
        assert!(f.preview.is_none());
        Ok(shown(&win))
    };
    let sound = about(&mut f, "d.wav")?;
    assert_eq!(sound, ["20\u{a0}sec", "8\u{a0}kHz", "16\u{a0}bits", "Mono"]);
    assert!(f.about.as_ref().unwrap().cover.is_none());
    let place = win.placed(DETAIL_THUMB);
    about(&mut f, "l.mp3")?;
    // The picture of the album takes the place of the sign, nothing moves.
    assert!(f.about.as_ref().unwrap().cover.is_some());
    assert_eq!(win.placed(DETAIL_THUMB), place);
    let fields: Vec<_> = (DETAIL_PIXELS..DETAIL_APP)
        .map(|id| win.value(id))
        .collect();
    let fields: Vec<_> = fields.iter().filter(|f| !f.is_empty()).collect();
    assert!(fields.ends_with(&[&"Night".into(), &"Orbit".into(), &"Tone".into()]));
    f.properties(&win);
    assert!(win.value(PROPERTIES).contains("Artist    Orbit"));
    f.end_preview(&win);
    let video = about(&mut f, "e.avi")?;
    assert_eq!(video[..3], ["64 × 48 px", "4\u{a0}sec", "10\u{a0}fps"]);
    assert!(f.about.as_ref().unwrap().cover.is_some());
    let document = about(&mut f, "f.pdf")?;
    assert_eq!(document, ["3", "A4", "PDF 1.7", ""]);
    assert!(f.about.as_ref().unwrap().cover.is_some());
    let unread = ["Could not read the file", "", "", ""];
    assert_eq!(about(&mut f, "g.mp3")?, unread);

    let text = about(&mut f, "h.md")?;
    assert_eq!(text, ["2", "2", "6", "UTF-8"]);
    assert_eq!(win.value(DETAIL_TEXT), "one\ntwo");
    let [_, _, _, height] = win.placed(DETAIL_TEXT).unwrap();
    assert_eq!(height, 2 * 18 + 24);
    let archive = about(&mut f, "j.zip")?;
    assert_eq!(archive[..2], ["2", "2.9 KB"]);
    assert!(win.placed(DETAIL_TEXT).is_none());
    // Files opens it itself, so its program says nothing.
    assert!(f.about.as_ref().unwrap().app.is_none());
    assert_eq!(about(&mut f, "k.zip")?, unread);

    // Another type only gets the name of its application, if there is one.
    choose(&mut f, &win, "i.nw-unknown-type");
    f.event(&win, Event::GalleryViewport)?;
    assert_eq!(shown(&win), [""; 4]);
    f.event(&win, Event::Timer(ABOUT_TIMER))?;
    let token = f.about.as_ref().unwrap().token.clone();
    let beside = preview::Beside {
        app: Some("Blender".into()),
        origin: None,
    };
    f.show_about(&win, &token, beside, Ok(Default::default()));
    assert_eq!(shown(&win), [""; 4]);
    assert_eq!(win.value(DETAIL_APP), "Blender");

    // The answer about a file that is no longer selected is dropped.
    choose(&mut f, &win, "d.wav");
    f.event(&win, Event::GalleryViewport)?;
    f.event(&win, Event::Timer(ABOUT_TIMER))?;
    let old = f.about.as_ref().unwrap().token.clone();
    choose(&mut f, &win, "f.pdf");
    f.event(&win, Event::GalleryViewport)?;
    assert!(cancelled(&old));
    let error = io::ErrorKind::Interrupted.into();
    f.show_about(&win, &old, Default::default(), Err(error));
    assert_eq!(win.value(DETAIL_PIXELS), "Reading…");
    Ok(())
}
