//! What plays now, as its program tells Windows, and the buttons it answers
//! to. The words are private: they are shown and never written anywhere.
use super::{
    audio::Runtime,
    shell::{Apartment, take_string},
    tasks::AppKey,
};
use std::{
    path::Path,
    sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    time::Duration,
};
use windows::{
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionMediaProperties as Properties,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    },
    Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY},
    core::{HSTRING, Result},
};

/// The volume waits on the same thread, and a program may never answer.
const PATIENCE: Duration = Duration::from_millis(100);
/// What a program needs to obey, before it is asked what it does now.
const OBEYS: Duration = Duration::from_millis(300);
const LONGEST: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Previous,
    Play,
    Pause,
    Next,
}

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
}

pub struct Media {
    manager: Option<Manager>,
    late: Option<Answer<Manager>>,
    asked: Asked,
    /// The last reading was told to come again.
    waited: bool,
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
        }
    }

    /// The inner `None` means that nothing plays or nobody says what, the
    /// outer one that the answer is late for the first time. What is shown may
    /// stay until the next reading then.
    pub fn read(&mut self) -> Option<Option<Playing>> {
        let playing = made_up().or_else(|| self.now());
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
        Some(Playing {
            app,
            title,
            artist,
            program: self.asked.program.clone(),
            commands: commands(status == Status::Playing, |command| {
                match command {
                    Command::Previous => controls.IsPreviousEnabled(),
                    Command::Play => controls.IsPlayEnabled(),
                    Command::Pause => controls.IsPauseEnabled(),
                    Command::Next => controls.IsNextEnabled(),
                }
                .unwrap_or(false)
            }),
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
        let Some(session) = self.session(|id| id == app) else {
            return false;
        };
        let answer = ask(|tx| {
            match command {
                Command::Previous => session.TrySkipPreviousAsync(),
                Command::Play => session.TryPlayAsync(),
                Command::Pause => session.TryPauseAsync(),
                Command::Next => session.TrySkipNextAsync(),
            }?
            .when(move |done| {
                let _ = tx.send(done);
            })
        });
        // A slow program may still do it.
        let (done, late) = wait(answer, PATIENCE);
        late.is_some() || done == Some(true)
    }
    #[cfg(any(test, feature = "test-profile"))]
    pub fn press(&self, _: &str, _: Command) -> bool {
        false
    }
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
    let playing = made_up().or_else(|| {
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
/// a test build. A fourth line stops the music.
fn made_up() -> Option<Playing> {
    let file = std::env::var_os("NEW_WIN_TEST_MEDIA").filter(|_| cfg!(feature = "test-profile"))?;
    let text = std::fs::read_to_string(file).ok()?;
    let mut lines = text.lines().map(str::to_owned);
    Some(Playing {
        app: "test".into(),
        title: lines.next()?,
        artist: lines.next()?,
        program: lines.next()?,
        commands: commands(lines.next().is_none(), |_| true),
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

    /// Only reads, and says nothing about what it has read.
    #[test]
    #[ignore = "asks Windows what plays now"]
    fn live_reading_is_quick() {
        let _sound = super::super::audio::Audio::connect().unwrap();
        let start = Instant::now();
        let mut media = Media::connect();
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
            println!("a program: {named:?}, buttons: {buttons:?}, {took:?}");
            assert!(took < PATIENCE * 10);
        }
        assert!(!media.press("nothing", Command::Pause));
    }
}
