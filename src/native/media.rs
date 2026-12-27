//! What plays now, as its program tells Windows, and the buttons it answers
//! to. The words are private: they are shown and never written anywhere.
use super::{
    audio::Runtime,
    local::image::{self, Bitmap},
    shell::{Apartment, take_string},
    tasks::AppKey,
};
use std::{
    path::Path,
    sync::{
        Arc,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    time::Duration,
};
use windows::{
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionMediaProperties as Properties,
        GlobalSystemMediaTransportControlsSessionPlaybackInfo as Playback,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    },
    Storage::Streams::DataReader,
    Win32::{
        System::SystemInformation::GetSystemTimeAsFileTime,
        UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY},
    },
    core::{Error, HSTRING, Result},
};

/// The volume waits on the same thread, and a program may never answer.
const PATIENCE: Duration = Duration::from_millis(100);
/// What a program needs to obey, before it is asked what it does now.
const OBEYS: Duration = Duration::from_millis(300);
const LONGEST: usize = 200;
/// The picture may come with the next reading.
const COVER: Duration = Duration::from_millis(40);
/// The file of a picture.
const LARGEST: u64 = 16 << 20;
/// Many programs tell the new title before the new picture, so they are asked
/// so many times.
const LOOKS: u8 = 5;
/// The units of the times that Windows tells.
const SECOND: i64 = 10_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Previous,
    Play,
    Pause,
    Next,
    /// To this second.
    To(u32),
}

/// Where it is now and how long it is, in seconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Time {
    pub at: u32,
    pub whole: u32,
    /// The program goes to another place when somebody asks.
    pub moves: bool,
}

/// Compared by its place in memory: a new picture is a new thing.
#[derive(Clone, Debug)]
pub struct Cover(pub Arc<Bitmap>);
impl PartialEq for Cover {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for Cover {}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Playing {
    /// The program that gets the commands, as Windows names it.
    pub app: String,
    pub title: String,
    pub artist: String,
    /// Its name for people, if there is one.
    pub program: String,
    /// What it can do now, in the order of the buttons.
    pub commands: Vec<Command>,
    /// Only for a reader that shows them.
    pub cover: Option<Cover>,
    pub time: Option<Time>,
}

type Answer<T> = Receiver<Result<T>>;
/// A title and an artist.
type Words = (String, String);

fn ask<T>(start: impl FnOnce(Sender<Result<T>>) -> Result<()>) -> Answer<T> {
    let (tx, rx) = channel();
    // Without an answer to come the channel is closed, which is a refusal.
    let _ = start(tx);
    rx
}

/// The answer, or the place where it will come later. A refusal is neither.
fn wait<T>(answer: Answer<T>, limit: Duration) -> (Option<T>, Option<Answer<T>>) {
    match answer.recv_timeout(limit) {
        Ok(found) => (found.ok(), None),
        Err(RecvTimeoutError::Timeout) => (None, Some(answer)),
        Err(RecvTimeoutError::Disconnected) => (None, None),
    }
}

fn clean(text: &HSTRING) -> String {
    let text = text.to_string_lossy();
    let words: Vec<_> = text.split_whitespace().collect();
    let letters = words.join(" ");
    let shown = letters.chars().filter(|c| !c.is_control());
    // A web page writes them too. Direction marks could turn the whole line.
    let shown = shown.filter(|c| !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'));
    shown.take(LONGEST).collect()
}

fn words(found: Properties) -> Result<Words> {
    Ok((clean(&found.Title()?), clean(&found.Artist()?)))
}

/// The file of the picture of what plays. Nothing is sent when there is none.
fn picture(found: &Properties, tx: Sender<Result<Vec<u8>>>) -> Result<()> {
    found.Thumbnail()?.OpenReadAsync()?.when(move |stream| {
        let _ = stream.and_then(|stream| {
            let size = stream.Size()?;
            if !(1..=LARGEST).contains(&size) {
                return Err(Error::empty());
            }
            let reader = DataReader::CreateDataReader(&stream)?;
            reader.LoadAsync(size as u32)?.when(move |loaded| {
                let _ = tx.send(loaded.and_then(|count| {
                    let mut file = vec![0; count as usize];
                    reader.ReadBytes(&mut file)?;
                    Ok(file)
                }));
            })
        });
    })
}

/// The decoder needs a thread of another kind than the sound does.
fn decoded(file: &[u8], side: u32) -> Option<Bitmap> {
    let read = || image::carried(file, 2 * side);
    std::thread::scope(|s| s.spawn(read).join()).ok()?.ok()
}

/// The second it is at and how many there are. A program tells the place only
/// now and then, `since` that it went on by itself.
fn place(from: i64, to: i64, told: i64, since: i64, rate: f64) -> Option<(u32, u32)> {
    const DAY: i64 = 24 * 60 * 60 * SECOND;
    let whole = to.checked_sub(from)?;
    // A live broadcast has no end, or one that is far away.
    if !(SECOND..DAY).contains(&whole) {
        return None;
    }
    let on = match (0..DAY).contains(&since) {
        true => (since as f64 * rate.clamp(0.0, 16.0)) as i64,
        false => 0,
    };
    let at = told.saturating_sub(from).saturating_add(on).clamp(0, whole);
    Some(((at / SECOND) as u32, (whole / SECOND) as u32))
}

fn time(session: &Session, now: &Playback, playing: bool) -> Option<Time> {
    let line = session.GetTimelineProperties().ok()?;
    let since = match playing {
        true => {
            let clock = unsafe { GetSystemTimeAsFileTime() };
            let clock = i64::from(clock.dwHighDateTime) << 32 | i64::from(clock.dwLowDateTime);
            clock - line.LastUpdatedTime().ok()?.UniversalTime
        }
        false => 0,
    };
    let rate = now.PlaybackRate().and_then(|rate| rate.Value());
    let (at, whole) = place(
        line.StartTime().ok()?.Duration,
        line.EndTime().ok()?.Duration,
        line.Position().ok()?.Duration,
        since,
        rate.unwrap_or(1.0),
    )?;
    let moves = now.Controls().and_then(|c| c.IsPlaybackPositionEnabled());
    let moves = moves.unwrap_or(false);
    Some(Time { at, whole, moves })
}

fn commands(playing: bool, can: impl Fn(Command) -> bool) -> Vec<Command> {
    let middle = if playing {
        Command::Pause
    } else {
        Command::Play
    };
    let mut all = vec![Command::Previous, middle, Command::Next];
    all.retain(|&command| can(command));
    all
}

/// The name in Start, or else the name of the file.
fn program(id: &str) -> String {
    let listed = || {
        let _sta = Apartment::enter().ok()?;
        let entry = HSTRING::from(format!(r"shell:AppsFolder\{id}"));
        unsafe {
            let item: IShellItem = SHCreateItemFromParsingName(&entry, None).ok()?;
            take_string(item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?).ok()?
        }
        .into_string()
        .ok()
        .filter(|name| name != id)
    };
    // The shell needs a thread of another kind than the sound does.
    let listed = std::thread::scope(|s| s.spawn(listed).join());
    listed.ok().flatten().unwrap_or_else(|| file_name(id))
}

fn file_name(id: &str) -> String {
    let file = Path::new(id);
    let program = file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    let name = file.file_stem().filter(|_| program);
    name.map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// What is known about the words of one program.
#[derive(Default)]
struct Asked {
    app: String,
    program: String,
    words: Option<Words>,
    late: Option<Answer<Words>>,
    /// The words that the picture belongs to, and how often to ask for it yet.
    of: Option<Words>,
    looks: u8,
    comes: Option<Answer<Vec<u8>>>,
    file: Vec<u8>,
    cover: Option<Cover>,
}

impl Asked {
    /// A slow program keeps the words it had. It is asked again only after it
    /// has answered, so a silent one is waited for only once.
    fn words(&mut self, ask: impl FnOnce() -> Answer<Words>) -> Option<Words> {
        let (answer, limit) = match self.late.take() {
            Some(late) => (late, Duration::ZERO),
            None => (ask(), PATIENCE),
        };
        let (words, late) = wait(answer, limit);
        if late.is_none() {
            self.words = words;
        }
        self.late = late;
        self.words.clone()
    }

    /// The old picture stays until the program has told the new one.
    fn cover(
        &mut self,
        ask: impl FnOnce() -> Answer<Vec<u8>>,
        read: impl Fn(&[u8]) -> Option<Bitmap>,
    ) -> Option<Cover> {
        let new = self.of != self.words;
        if new {
            self.of.clone_from(&self.words);
            (self.looks, self.comes) = (LOOKS, None);
        }
        let answer = match self.comes.take() {
            Some(comes) => comes,
            None if self.looks == 0 => return self.cover.clone(),
            None => {
                self.looks -= 1;
                ask()
            }
        };
        let (file, comes) = wait(answer, if new { COVER } else { Duration::ZERO });
        self.comes = comes;
        match file {
            Some(file) if file != self.file => {
                self.cover = read(&file).map(|picture| Cover(Arc::new(picture)));
                self.file = file;
            }
            Some(_) => {}
            None if self.comes.is_none() && self.looks == 0 => {
                (self.cover, self.file) = (None, Vec::new());
            }
            None => {}
        }
        self.cover.clone()
    }
}

pub struct Media {
    manager: Option<Manager>,
    late: Option<Answer<Manager>>,
    asked: Asked,
    /// The last reading was told to come again.
    waited: bool,
    /// The side of the picture in pixels. Without one nobody asks for it, nor
    /// for the time.
    pub side: u32,
}

impl Media {
    /// The caller has entered COM for as long as this lives.
    pub fn connect() -> Self {
        let answer = ask(|tx| {
            Manager::RequestAsync()?.when(move |found| {
                let _ = tx.send(found);
            })
        });
        let (manager, late) = wait(answer, PATIENCE);
        Self {
            manager,
            late,
            asked: Asked::default(),
            waited: false,
            side: 0,
        }
    }

    /// The inner `None` means that nothing plays or nobody says what, the
    /// outer one that the answer is late for the first time. What is shown may
    /// stay until the next reading then.
    pub fn read(&mut self) -> Option<Option<Playing>> {
        let playing = made_up(self.side).or_else(|| self.now());
        let late = self.late.is_some() || self.asked.late.is_some();
        self.waited = playing.is_none() && late && !self.waited;
        (!self.waited).then_some(playing)
    }
    fn now(&mut self) -> Option<Playing> {
        if let Some(late) = self.late.take() {
            (self.manager, self.late) = wait(late, Duration::ZERO);
        }
        let session = self.manager.as_ref()?.GetCurrentSession().ok()?;
        self.playing(&session)
    }
    fn playing(&mut self, session: &Session) -> Option<Playing> {
        let app = session.SourceAppUserModelId().ok()?.to_string_lossy();
        let now = session.GetPlaybackInfo().ok()?;
        let status = now.PlaybackStatus().ok()?;
        if status == Status::Closed {
            return None;
        }
        let controls = now.Controls().ok()?;
        if self.asked.app != app {
            self.asked = Asked {
                program: program(&app),
                app: app.clone(),
                ..Default::default()
            };
        }
        let (title, artist) = self.asked.words(|| {
            ask(|tx| {
                session.TryGetMediaPropertiesAsync()?.when(move |found| {
                    let _ = tx.send(found.and_then(words));
                })
            })
        })?;
        let playing = status == Status::Playing;
        let side = self.side;
        let cover = match side {
            0 => None,
            _ => self.asked.cover(
                || {
                    ask(|tx| {
                        session.TryGetMediaPropertiesAsync()?.when(move |found| {
                            let _ = found.and_then(|found| picture(&found, tx));
                        })
                    })
                },
                |file| decoded(file, side),
            ),
        };
        Some(Playing {
            app,
            title,
            artist,
            program: self.asked.program.clone(),
            commands: commands(playing, |command| {
                match command {
                    Command::Previous => controls.IsPreviousEnabled(),
                    Command::Play => controls.IsPlayEnabled(),
                    Command::Pause => controls.IsPauseEnabled(),
                    Command::Next => controls.IsNextEnabled(),
                    Command::To(_) => controls.IsPlaybackPositionEnabled(),
                }
                .unwrap_or(false)
            }),
            cover,
            time: (side > 0).then(|| time(session, &now, playing)).flatten(),
        })
    }

    fn session(&self, wanted: impl Fn(&str) -> bool) -> Option<Session> {
        let named = |id: Result<HSTRING>| id.is_ok_and(|id| wanted(&id.to_string_lossy()));
        let manager = self.manager.as_ref()?;
        // A program can have several, and the row shows the current one.
        let others = manager.GetSessions().into_iter().flatten();
        let mut sessions = manager.GetCurrentSession().into_iter().chain(others);
        sessions.find(|s| named(s.SourceAppUserModelId()))
    }

    /// Only the program that was shown gets it. False if it refused.
    #[cfg(not(any(test, feature = "test-profile")))]
    pub fn press(&self, app: &str, command: Command) -> bool {
        self.session(|id| id == app)
            .is_some_and(|session| send(&session, command))
    }
    #[cfg(any(test, feature = "test-profile"))]
    pub fn press(&self, _: &str, _: Command) -> bool {
        false
    }
}

#[cfg(any(test, not(feature = "test-profile")))]
fn send(session: &Session, command: Command) -> bool {
    let answer = ask(|tx| {
        match command {
            Command::Previous => session.TrySkipPreviousAsync(),
            Command::Play => session.TryPlayAsync(),
            Command::Pause => session.TryPauseAsync(),
            Command::Next => session.TrySkipNextAsync(),
            Command::To(second) => {
                let from = session.GetTimelineProperties()?.StartTime()?.Duration;
                let place = from + i64::from(second) * SECOND;
                session.TryChangePlaybackPositionAsync(place)
            }
        }?
        .when(move |done| {
            let _ = tx.send(done);
        })
    });
    // A slow program may still do it.
    let (done, late) = wait(answer, PATIENCE);
    late.is_some() || done == Some(true)
}

/// What this program plays, also while another one is the current one for
/// Windows. It gets the command first, and false means that it refused.
pub fn of(app: &AppKey, command: Option<(String, Command)>) -> (bool, Option<Playing>) {
    let Ok(_runtime) = Runtime::enter() else {
        return (command.is_none(), None);
    };
    let mut media = Media::connect();
    let done = command.is_none_or(|(player, command)| {
        let done = media.press(&player, command);
        std::thread::sleep(OBEYS);
        done
    });
    let playing = made_up(0).or_else(|| {
        let session = media.session(|id| belongs(id, app))?;
        media.playing(&session)
    });
    (done, playing)
}

/// Whether the player with this ID is this program. The ID is mostly the name
/// of its file or of its package. Another one is not guessed.
fn belongs(id: &str, app: &AppKey) -> bool {
    let path = match app {
        AppKey::App(own) => return own.eq_ignore_ascii_case(id),
        AppKey::Image(path) => path,
        _ => return false,
    };
    let names = [path.file_name(), path.file_stem()];
    if names
        .into_iter()
        .flatten()
        .any(|n| n.eq_ignore_ascii_case(id))
    {
        return true;
    }
    // `Name_publisher!App` lives in the folder `Name_1.0.0.0_x64__publisher`.
    let package = id
        .split_once('!')
        .and_then(|(name, _)| name.rsplit_once('_'));
    package.is_some_and(|(name, publisher)| {
        path.iter().filter_map(|part| part.to_str()).any(|part| {
            let version = part.strip_prefix(name);
            version.is_some_and(|v| v.starts_with('_') && v.ends_with(&format!("_{publisher}")))
        })
    })
}

/// A file with a title, an artist and a program on its lines, for pictures of
/// a test build. Words on the fourth line stop the music. Then there can be the
/// path of a picture, and the second it is at with the number of all.
fn made_up(side: u32) -> Option<Playing> {
    let file = std::env::var_os("NEW_WIN_TEST_MEDIA").filter(|_| cfg!(feature = "test-profile"))?;
    let text = std::fs::read_to_string(file).ok()?;
    let mut lines = text.lines().map(str::to_owned);
    Some(Playing {
        app: "test".into(),
        title: lines.next()?,
        artist: lines.next()?,
        program: lines.next()?,
        commands: commands(lines.next().is_none_or(|line| line.is_empty()), |_| true),
        cover: lines.next().filter(|_| side > 0).and_then(|file| {
            // One picture as long as the program runs, as from a real player.
            static KNOWN: std::sync::OnceLock<Option<Cover>> = std::sync::OnceLock::new();
            let read = || decoded(&std::fs::read(file).ok()?, side);
            let known = KNOWN.get_or_init(|| read().map(|picture| Cover(Arc::new(picture))));
            known.clone()
        }),
        time: lines.next().filter(|_| side > 0).and_then(|line| {
            let (at, whole) = line.split_once(' ')?;
            let (at, whole) = (at.parse().ok()?, whole.parse().ok()?);
            let moves = true;
            Some(Time { at, whole, moves })
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn a_silent_program_is_waited_for_only_once() {
        let mut asked = Asked::default();
        let (tx, rx) = channel();
        assert_eq!(asked.words(|| rx), None);
        let start = Instant::now();
        for _ in 0..50 {
            assert_eq!(asked.words(|| panic!("asked twice")), None);
        }
        assert!(start.elapsed() < PATIENCE);
        // The late answer counts, and stays while the next one is late too.
        let song = ("Title".to_owned(), "Artist".to_owned());
        tx.send(Ok(song.clone())).unwrap();
        assert_eq!(asked.words(|| panic!("asked twice")), Some(song.clone()));
        let (_tx, rx) = channel();
        assert_eq!(asked.words(|| rx), Some(song));
    }

    #[test]
    fn a_late_answer_is_no_news_only_once() {
        let (_tx, rx) = channel();
        let mut media = Media {
            manager: None,
            late: Some(rx),
            asked: Asked::default(),
            waited: false,
            side: 0,
        };
        assert_eq!(media.read(), None);
        assert_eq!(media.read(), Some(None));
        // Windows has refused, and nothing is awaited any more.
        media.late = None;
        assert_eq!(media.read(), Some(None));
    }

    #[test]
    fn a_player_belongs_only_to_its_own_program() {
        let file = |path: &str| AppKey::Image(path.into());
        let chrome = file(r"C:\Program Files\Google\Chrome\Application\chrome.exe");
        let store = r"C:\Program Files\WindowsApps\SpotifyAB.SpotifyMusic_1.2.3.0_x64__zpdnek\";
        let spotify = file(&format!("{store}Spotify.exe"));
        let player = AppKey::App("Microsoft.ZuneMusic_8wek!Microsoft.ZuneMusic".into());
        for (id, app) in [
            ("Chrome", &chrome),
            ("chrome.exe", &chrome),
            ("SpotifyAB.SpotifyMusic_zpdnek!Spotify", &spotify),
            ("Microsoft.ZuneMusic_8wek!Microsoft.ZuneMusic", &player),
        ] {
            assert!(belongs(id, app), "{id}");
            for other in [&chrome, &spotify, &player, &AppKey::Files] {
                assert_eq!(belongs(id, other), other == app, "{id}");
            }
        }
        for id in ["", "!", "_!", "MSEdge", "SpotifyAB.Spotify_zpdnek!Spotify"] {
            assert!(!belongs(id, &chrome) && !belongs(id, &spotify), "{id}");
        }
    }

    #[test]
    fn a_refusal_leaves_no_words() {
        let mut asked = Asked {
            words: Some(Words::default()),
            ..Default::default()
        };
        assert_eq!(asked.words(|| channel().1), None);
        asked.words = Some(Words::default());
        let refused = ask(|tx| {
            let _ = tx.send(Err(windows::Win32::Foundation::E_FAIL.into()));
            Ok(())
        });
        assert_eq!(asked.words(|| refused), None);
    }

    #[test]
    fn the_place_goes_on_while_it_plays_and_a_broadcast_has_none() {
        let at = |told: i64, since: i64, rate| {
            place(
                5 * SECOND,
                185 * SECOND,
                told * SECOND,
                since * SECOND,
                rate,
            )
        };
        assert_eq!(at(65, 0, 1.0), Some((60, 180)));
        assert_eq!(at(65, 10, 1.0), Some((70, 180)));
        assert_eq!(at(65, 10, 2.0), Some((80, 180)));
        assert_eq!(at(65, 1000, 1.0), Some((180, 180)));
        // Never told when, or by a clock that was changed since.
        assert_eq!(at(65, 400 * 366 * 86_400, 1.0), Some((60, 180)));
        assert_eq!(at(65, -9, 1.0), Some((60, 180)));
        assert_eq!(at(0, 0, 1.0), Some((0, 180)));
        assert_eq!(place(0, 0, 0, 0, 1.0), None);
        assert_eq!(place(0, i64::MAX, 0, 0, 1.0), None);
        assert_eq!(place(i64::MIN, i64::MAX, 0, 0, 1.0), None);
    }

    #[test]
    fn a_picture_is_read_where_the_sound_is() {
        let mut file = b"BM".to_vec();
        for value in [58u32, 0, 54, 40, 1, 1, 24 << 16 | 1, 0, 4, 0, 0, 0, 0] {
            file.extend(value.to_le_bytes());
        }
        file.extend([1, 2, 3, 0]);
        let _runtime = Runtime::enter().unwrap();
        let picture = decoded(&file, 40).unwrap();
        assert_eq!((picture.width, picture.height), (1, 1));
        assert_eq!(picture.pixels, [1, 2, 3, 255]);
        assert!(decoded(b"BM", 40).is_none() && decoded(b"", 40).is_none());
    }

    #[test]
    fn a_picture_belongs_to_its_words_and_a_late_one_still_comes() {
        let mut asked = Asked::default();
        let read = |file: &[u8]| {
            let pixels = file.to_vec();
            let (width, height, source) = (1, 1, (1, 1));
            (file != b"bad").then_some(Bitmap {
                source,
                width,
                height,
                pixels,
            })
        };
        let sends = |file: &'static [u8]| {
            move || {
                ask(move |tx| {
                    tx.send(Ok(file.to_vec())).unwrap();
                    Ok(())
                })
            }
        };
        let none = || ask::<Vec<u8>>(|_| Ok(()));
        let shown = |cover: Option<Cover>| cover.map(|cover| cover.0.pixels.clone());
        let song = |title: &str| Some((title.to_owned(), String::new()));
        asked.words = song("one");
        let first = asked.cover(sends(b"1"), read);
        assert_eq!(shown(first.clone()), Some(b"1".to_vec()));
        assert_eq!(asked.cover(sends(b"1"), read), first, "the same thing");
        // The next song, and a program that is slow with its picture.
        asked.words = song("two");
        assert_eq!(asked.cover(sends(b"1"), read), first);
        let (tx, late) = channel();
        assert_eq!(asked.cover(|| late, read), first);
        tx.send(Ok(b"2".to_vec())).unwrap();
        let second = asked.cover(|| panic!("the answer is on its way"), read);
        assert_eq!(shown(second.clone()), Some(b"2".to_vec()));
        for _ in 0..LOOKS {
            asked.cover(sends(b"2"), read);
        }
        let asks = || panic!("it is known by now");
        assert_eq!(asked.cover(asks, read), second);
        // The third one has none.
        asked.words = song("three");
        let covers: Vec<_> = (0..LOOKS).map(|_| asked.cover(none, read)).collect();
        assert_eq!((covers[0].clone(), &covers[4]), (second, &None));
        asked.words = song("four");
        assert_eq!(asked.cover(sends(b"bad"), read), None);
    }

    #[test]
    fn only_what_the_program_can_do_has_a_button() {
        use Command::*;
        assert_eq!(commands(true, |_| true), [Previous, Pause, Next]);
        assert_eq!(commands(false, |_| true), [Previous, Play, Next]);
        assert_eq!(commands(true, |c| c == Pause), [Pause]);
        assert_eq!(commands(true, |c| c == Play), []);
    }

    #[test]
    fn words_are_one_line_and_a_file_is_named_without_its_path() {
        let text = HSTRING::from("  A\r\nlong \u{7}title ");
        assert_eq!(clean(&text), "A long title");
        assert_eq!(clean(&HSTRING::from("й".repeat(900))).chars().count(), 200);
        assert_eq!(clean(&HSTRING::from("a\u{202e}b\u{2066}c")), "abc");
        assert_eq!(file_name(r"{6D809377-6AF0}\Player\player.exe"), "player");
        assert_eq!(file_name("Spotify.exe"), "Spotify");
        assert_eq!(file_name("308046B0AF4A39CB"), "");
        assert_eq!(file_name("Vendor.App_1abc!App"), "");
    }

    /// Only a player that PowerShell runs for this test gets any command.
    #[test]
    #[ignore = "needs a player of its own, run by PowerShell"]
    fn a_real_player_shows_its_picture_and_goes_to_a_second() {
        let _runtime = Runtime::enter().unwrap();
        let mut media = Media::connect();
        media.side = 38;
        let own = |id: &str| id.to_ascii_lowercase().contains("powershell");
        let session = media.session(own).expect("no player of PowerShell");
        let mut read = |wait| {
            std::thread::sleep(Duration::from_millis(wait));
            let start = Instant::now();
            let now = media.playing(&session).unwrap();
            let (cover, time) = (now.cover.is_some(), now.time);
            println!("{:?} {time:?} {cover} {:?}", now.commands, start.elapsed());
            now
        };
        for _ in 0..4 {
            read(300);
        }
        let first = read(0);
        assert_eq!((&*first.title, &*first.artist), ("Test song", "Test"));
        let picture = first.cover.clone().expect("no picture").0;
        assert_eq!((picture.width, picture.height), (76, 76));
        let time = first.time.expect("no time");
        assert!(time.moves && time.whole == 60 && time.at < 40, "{time:?}");
        let later = read(2100);
        assert_eq!(later.cover, first.cover, "the same picture");
        assert!(later.time.unwrap().at >= time.at + 2);
        assert!(send(&session, Command::To(45)));
        let there = read(1000).time.unwrap().at;
        assert!((45..=47).contains(&there), "{there}");
        assert!(send(&session, Command::Pause));
        let stands = read(1000);
        assert!(stands.commands.contains(&Command::Play));
        assert_eq!(read(1500).time, stands.time);
    }

    /// Only reads, and says nothing about what it has read.
    #[test]
    #[ignore = "asks Windows what plays now"]
    fn live_reading_is_quick() {
        let _sound = super::super::audio::Audio::connect().unwrap();
        let start = Instant::now();
        let mut media = Media::connect();
        media.side = 40;
        println!(
            "connected: {} {:?}",
            media.manager.is_some(),
            start.elapsed()
        );
        for _ in 0..3 {
            let start = Instant::now();
            let playing = media.read().flatten();
            let took = start.elapsed();
            let named = playing.as_ref().map(|p| !p.program.is_empty());
            let buttons = playing.as_ref().map(|p| p.commands.len());
            let cover = playing.as_ref().map(|p| p.cover.is_some());
            let time = playing.as_ref().map(|p| p.time.is_some());
            println!("a program: {named:?}, buttons: {buttons:?}, {took:?}");
            println!("a cover: {cover:?}, a time: {time:?}");
            assert!(took < PATIENCE * 10);
        }
        assert!(!media.press("nothing", Command::Pause));
    }
}
