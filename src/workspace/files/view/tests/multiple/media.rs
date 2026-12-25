use super::{
    picture::{canvas, choose, finish},
    *,
};
use crate::workspace::controls::picture::Player;
use new_win::native::archive::{Format, Level, Writer};
use std::time::Duration;

#[path = "../../../../../../tests/fixtures/media.rs"]
mod samples;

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
fn a_video_fills_the_screen_and_escape_first_leaves_it() -> Result<()> {
    let (sample, win, mut f) = Sample::open("video")?;
    fs::write(sample.0.join("d.avi"), samples::avi(64, 48, 40))?;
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
    press(&mut f, VK_ESCAPE, PIC_FULL);
    assert!(!canvas(&f).layout.get().full && f.preview.is_some());
    assert_eq!(win.size(), size);
    assert!(player(&f).playing.get());
    press(&mut f, VK_ESCAPE, PICTURE);
    assert!(f.preview.is_none());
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
    fs::write(sample.0.join("l.mp3"), samples::mp3(&tags))?;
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
    about(&mut f, "l.mp3")?;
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
    f.show_about(&win, &token, Some("Blender".into()), Ok(Default::default()));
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
    f.show_about(&win, &old, None, Err(io::ErrorKind::Interrupted.into()));
    assert_eq!(win.value(DETAIL_PIXELS), "Reading…");
    Ok(())
}
