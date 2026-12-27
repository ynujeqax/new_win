use super::*;
use crate::start::paths::Query;
use std::sync::atomic::AtomicUsize;

#[path = "../../../../tests/fixtures/media.rs"]
mod samples;

fn item(path: &Path) -> Item {
    let query = Query::parse(path.to_str().unwrap()).unwrap().unwrap();
    query.resolve().unwrap()
}

fn until(what: &str, ready: impl Fn() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn folder(name: &str) -> io::Result<PathBuf> {
    // A stopped test leaves its folder, and Windows gives its number again.
    let now = std::time::SystemTime::UNIX_EPOCH
        .elapsed()
        .unwrap()
        .as_nanos();
    let own = format!("nw-media-{name}-{}-{now}", std::process::id());
    let root = std::env::temp_dir().join(own);
    fs::create_dir(&root)?;
    Ok(root)
}

#[test]
fn a_sound_plays_moves_and_shows_its_shape() -> io::Result<()> {
    let root = folder("sound")?;
    let path = root.join("half.wav");
    fs::write(&path, samples::wav(2))?;
    let told = Arc::new(AtomicUsize::new(0));
    let count = told.clone();
    let media = open(
        &item(&path),
        || false,
        move || {
            count.fetch_add(1, Ordering::Relaxed);
        },
    )?;
    media.mute(true)?;
    assert_eq!(media.details.duration, Some(Duration::from_secs(2)));
    let sound = media.details.sound.clone().unwrap();
    assert_eq!((sound.rate, sound.bits, sound.channels), (8000, 16, 1));
    assert!(media.details.video.is_none() && !media.playing());
    media.seek(Duration::from_millis(1500))?;
    until("moved", || media.position() >= Duration::from_millis(1400));
    media.play()?;
    until("started", || told.load(Ordering::Relaxed) > 0);
    until("ended", || {
        !media.playing() && media.position() >= Duration::from_millis(1900)
    });
    media.listen();
    // The end is where it starts over.
    media.play()?;
    until("started over", || {
        media.playing() && media.position() < Duration::from_millis(1400)
    });
    media.pause()?;
    until("paused", || !media.playing());
    let bars = wave(&item(&path), || false)?;
    assert_eq!(bars.len(), BARS);
    assert!(bars[10] < 0.3 && bars[BARS - 10] > 0.9, "{bars:?}");
    let stopped = wave(&item(&path), || true).unwrap_err();
    assert_eq!(stopped.kind(), io::ErrorKind::Interrupted);
    // The player keeps the file open, yet it can be renamed and removed.
    let moved = root.join("moved.wav");
    fs::rename(&path, &moved)?;
    fs::remove_file(&moved)?;
    drop(media);
    let broken = root.join("broken.mp3");
    fs::write(&broken, b"no sound here")?;
    assert!(open(&item(&broken), || false, || {}).is_err());
    fs::remove_file(broken)?;
    fs::remove_dir(root)
}

#[test]
fn a_player_starts_afresh_with_every_file() -> io::Result<()> {
    let root = folder("again")?;
    let told = Arc::new(AtomicUsize::new(0));
    for n in 1..=6 {
        let path = root.join(format!("{n}.wav"));
        fs::write(&path, samples::wav(n))?;
        let count = told.clone();
        let media = open(
            &item(&path),
            || false,
            move || {
                count.fetch_add(1, Ordering::Relaxed);
            },
        )?;
        assert_eq!(media.details.duration, Some(Duration::from_secs(n.into())));
        assert!(!media.playing() && !media.muted() && media.position().is_zero());
        assert_eq!((media.speed(), media.volume()), (1., 1.));
        media.mute(true)?;
        media.set_volume(0.2)?;
        media.set_speed(2.)?;
        media.play()?;
        until("plays", || media.playing());
        drop(media);
        until("closed", || IDLE.lock().is_ok_and(|idle| !idle.is_empty()));
        // Nobody hears of a file that was closed.
        let before = told.load(Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(told.load(Ordering::Relaxed), before);
    }
    fs::remove_dir_all(root)
}

#[test]
fn a_sound_names_its_title_artist_and_album() -> io::Result<()> {
    let root = folder("tags")?;
    let path = root.join("song.mp3");
    let read = |texts: &[(&[u8; 4], &str)]| {
        fs::write(&path, samples::mp3(texts))?;
        Ok::<_, io::Error>(open(&item(&path), || false, || {})?.details.clone())
    };
    let details = read(&[
        (b"TIT2", "Перша\nпісня"),
        (b"TPE1", "Orbit"),
        (b"TALB", "  "),
    ])?;
    assert_eq!(details.sound.unwrap().rate, 44100);
    assert_eq!(details.tags.title.as_deref(), Some("Перша пісня"));
    assert_eq!(details.tags.artist.as_deref(), Some("Orbit"));
    assert_eq!(details.tags.album, None);
    assert_eq!(read(&[])?.tags, Tags::default());
    fs::remove_file(&path)?;
    fs::remove_dir(root)
}

#[test]
fn a_sound_gives_the_picture_of_its_album_also_to_its_folder() -> io::Result<()> {
    let root = folder("art")?;
    let path = root.join("song.mp3");
    let write = |picture: &[u8]| fs::write(&path, samples::album(&[(b"TIT2", "Night")], picture));
    write(&samples::square(200, [255, 0, 0]))?;
    let mut media = open(&item(&path), || false, || {})?;
    assert_eq!(media.details.tags.title.as_deref(), Some("Night"));
    let art = media.art(64).unwrap();
    assert_eq!((art.source, art.width, art.height), ((200, 200), 64, 64));
    assert_eq!(art.pixels[..4], [255, 0, 0, 255]);
    assert!(media.art(64).is_none());
    drop(media);
    assert_eq!(cover(&item(&path), 32, || false)?.bitmap.width, 32);
    let stopped = cover(&item(&path), 32, || true).unwrap_err();
    assert_eq!(stopped.kind(), io::ErrorKind::Interrupted);
    // A picture of the folder itself goes before the one of a sound.
    let first = || Ok::<_, io::Error>(image::cover(&item(&root), 32, || false)?.bitmap.pixels);
    assert_eq!(first()?[..4], [255, 0, 0, 255]);
    fs::write(root.join("z.bmp"), samples::square(200, [0, 0, 255]))?;
    assert_eq!(first()?[..4], [0, 0, 255, 255]);
    // What is no picture is as good as none.
    for nothing in [&b"BM and no more"[..], b"text", b""] {
        write(nothing)?;
        assert!(cover(&item(&path), 32, || false).is_err());
        assert!(open(&item(&path), || false, || {})?.art(32).is_none());
    }
    fs::remove_dir_all(root)
}

#[test]
fn artists_that_windows_repeats_are_named_once() {
    assert_eq!(tags::each_once("Orbit; Orbit"), "Orbit");
    assert_eq!(tags::each_once("Orbit; Tone; Orbit"), "Orbit; Tone");
    assert_eq!(tags::each_once("Orbit"), "Orbit");
}

#[test]
fn a_video_shows_its_first_picture_and_the_one_it_moved_to() -> io::Result<()> {
    let root = folder("video")?;
    let path = root.join("colors.avi");
    fs::write(&path, samples::avi(64, 48, 20))?;
    let media = open(&item(&path), || false, || {})?;
    let video = media.details.video.clone().unwrap();
    assert_eq!((video.width, video.height), (64, 48));
    assert_eq!(video.rate, Some(10.));
    media.fit(128, 96, 6, 0x0f0f0f);
    let blue = || media.with_frame(|b| (b.width, b.height, b.pixels[(48 * 128 + 64) * 4]));
    until("first picture", || {
        blue().is_some_and(|(w, h, blue)| (w, h) == (128, 96) && blue < 40)
    });
    let corner = media.with_frame(|b| [b.pixels[0], b.pixels[1], b.pixels[2]]);
    assert_eq!(corner, Some([0x0f; 3]));
    media.seek(Duration::from_millis(1500))?;
    until("another picture", || blue().is_some_and(|b| b.2 > 200));
    // At rest Windows makes no pictures, yet a jump and a new size show one.
    let made = || media.player.IsVideoFrameServerEnabled().unwrap();
    let rests = || {
        media.listen();
        !made()
    };
    until("at rest", rests);
    for (to, blues) in [(0, 0..40), (1500, 200..256), (0, 0..40)] {
        let start = Instant::now();
        media.seek(Duration::from_millis(to))?;
        assert!(made());
        let right = || blue().is_some_and(|b| blues.contains(&i32::from(b.2)));
        until("the picture of the other place", right);
        assert!(start.elapsed() < Duration::from_secs(1));
        until("at rest again", rests);
        assert!(right());
    }
    media.fit(64, 48, 0, 0);
    assert_eq!(media.with_frame(|b| (b.width, b.height)), Some((64, 48)));
    media.fit(128, 96, 6, 0x0f0f0f);
    // A picture to keep is as large as the video, without round corners.
    let still = media.still()?;
    assert_eq!((still.width, still.height), (64, 48));
    assert!(still.pixels[0] < 40 && still.pixels[2] > 200 && still.pixels[3] == 255);
    assert_eq!(blue(), Some((128, 96, still.pixels[(24 * 64 + 32) * 4])));
    media.mute(true)?;
    media.set_speed(2.)?;
    assert_eq!(media.speed(), 2.);
    media.play()?;
    until("plays", || {
        media.listen();
        made()
    });
    until("another picture while it plays", || {
        blue().is_some_and(|b| b.2 > 200)
    });
    assert_eq!(media.speed(), 2.);
    drop(media);
    // The player lets go of the file a moment later.
    until("closed", || fs::remove_file(&path).is_ok());
    fs::remove_dir(root)
}

#[test]
fn a_video_gives_a_picture_that_is_not_dark() -> io::Result<()> {
    let root = folder("still")?;
    let path = root.join("late.avi");
    let (black, red, blue) = ([0; 3], [0, 0, 255], [255, 0, 0]);
    fs::write(
        &path,
        samples::film((64, 48), 20, [[black; 2], [red, blue]]),
    )?;
    let still = cover(&item(&path), 32, || false)?.bitmap;
    assert_eq!(
        (still.width, still.height, still.source),
        (32, 24, (64, 48))
    );
    let at = |y: usize| still.pixels.as_chunks::<4>().0[y * 32 + 16];
    assert!(at(3)[2] > 200 && at(3)[0] < 60, "{:?}", at(3));
    assert!(at(20)[0] > 200 && at(20)[2] < 60, "{:?}", at(20));
    // The folder shows the same one.
    let above = image::cover(&item(&root), 32, || false)?.bitmap.pixels;
    assert_eq!(above, still.pixels);
    // Nothing better than a dark one is found.
    fs::write(&path, samples::film((64, 48), 20, [[black; 2]; 2]))?;
    let dark = cover(&item(&path), 500, || false)?.bitmap;
    assert_eq!((dark.width, dark.height), (64, 48));
    fs::write(&path, b"RIFF and nothing else")?;
    assert!(cover(&item(&path), 32, || false).is_err());
    let stopped = cover(&item(&path), 32, || true).unwrap_err();
    assert_eq!(stopped.kind(), io::ErrorKind::Interrupted);
    fs::remove_dir_all(root)
}

#[test]
fn a_file_of_unknown_length_starts_over_after_its_end() -> io::Result<()> {
    let root = folder("endless")?;
    let path = root.join("cut.mkv");
    fs::write(&path, samples::endless_mkv(false))?;
    let media = open(&item(&path), || false, || {})?;
    media.mute(true)?;
    let details = &media.details;
    assert!(details.duration.is_none() && details.sound.is_some() && !details.unseen);
    media.play()?;
    until("near its end", || {
        media.position() > Duration::from_millis(1500)
    });
    until("ended", || !media.playing());
    media.play()?;
    until("started over", || {
        let at = media.position();
        !at.is_zero() && at < Duration::from_secs(1)
    });
    drop(media);
    until("closed", || fs::remove_file(&path).is_ok());
    fs::remove_dir(root)
}

#[test]
fn a_picture_without_a_decoder_is_told_apart_from_no_picture() -> io::Result<()> {
    let root = folder("unseen")?;
    let half = root.join("odd.mkv");
    fs::write(&half, samples::endless_mkv(true))?;
    let media = open(&item(&half), || false, || {})?;
    let details = &media.details;
    assert!(details.unseen && details.video.is_none() && details.sound.is_some());
    // Nothing can be played here, and the file is free at once.
    let path = root.join("odd.avi");
    fs::write(&path, samples::strange_avi())?;
    assert!(open(&item(&path), || false, || {}).is_err());
    drop(media);
    for path in [path, half] {
        until("closed", || fs::remove_file(&path).is_ok());
    }
    fs::remove_dir(root)
}
