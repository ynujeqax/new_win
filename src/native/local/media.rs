//! Sound and video of a verified local file, played by Windows. The player
//! gets a stream over our own handle. It is closed together with the preview.
use super::*;
use crate::start::paths::Item;
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use windows::{
    Foundation::{TimeSpan, TypedEventHandler},
    Media::{
        Core::MediaSource,
        Playback::{MediaPlaybackItem, MediaPlaybackSession, MediaPlaybackState, MediaPlayer},
    },
    Win32::System::Com::CoIncrementMTAUsage,
    core::HSTRING,
};
mod frame;
mod still;
mod tags;
mod wave;

pub use tags::Tags;
pub use wave::{BARS, wave};

/// Enough for a slow drive. A file that says nothing for longer is refused.
const PATIENCE: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Audio,
    Video,
}

fn format(path: &Path) -> Option<(Kind, &'static str)> {
    use Kind::{Audio, Video};
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "mp3" => (Audio, "audio/mpeg"),
        "m4a" => (Audio, "audio/mp4"),
        "aac" => (Audio, "audio/aac"),
        "flac" => (Audio, "audio/flac"),
        "wav" => (Audio, "audio/wav"),
        "wma" => (Audio, "audio/x-ms-wma"),
        "ogg" | "oga" | "opus" => (Audio, "audio/ogg"),
        "mp4" | "m4v" => (Video, "video/mp4"),
        "mov" => (Video, "video/quicktime"),
        "avi" => (Video, "video/avi"),
        "wmv" => (Video, "video/x-ms-wmv"),
        "mkv" => (Video, "video/x-matroska"),
        "webm" => (Video, "video/webm"),
        "3gp" => (Video, "video/3gpp"),
        _ => return None,
    })
}

pub fn kind(path: &Path) -> Option<Kind> {
    format(path).map(|f| f.0)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sound {
    pub codec: String,
    pub rate: u32,
    pub bits: u32,
    pub channels: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Moving {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub rate: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Details {
    /// Nothing for a stream without a known end.
    pub duration: Option<Duration>,
    pub sound: Option<Sound>,
    pub video: Option<Moving>,
    /// There is a picture that Windows cannot decode.
    pub unseen: bool,
    /// Only read from sounds.
    pub tags: Tags,
}

#[derive(Default)]
struct Shared {
    opened: AtomicBool,
    failed: AtomicBool,
    ended: AtomicBool,
    /// A notice is on its way, so another one would say nothing new.
    told: AtomicBool,
    closed: AtomicBool,
    /// A picture came since the file was opened or the last jump began.
    seen: AtomicBool,
    /// A jump is on its way.
    moving: AtomicBool,
    /// Windows makes no new pictures.
    resting: AtomicBool,
    frame: Mutex<frame::Frame>,
}

/// Windows keeps something of every player it has made until the program ends,
/// also of a closed one. So the players that played well are used again.
static IDLE: Mutex<Vec<MediaPlayer>> = Mutex::new(Vec::new());
/// One for the quick look and one for the details.
const IDLE_MOST: usize = 2;

/// What tells the player to stop calling us.
type Silence = Box<dyn Fn(&MediaPlayer) -> windows::core::Result<()> + Send>;

/// Lets go of its file. A player that does not follow is closed.
fn retire(player: &MediaPlayer, calls: &[Silence]) -> windows::core::Result<()> {
    player.Pause()?;
    calls.iter().try_for_each(|silence| silence(player))?;
    player.SetIsVideoFrameServerEnabled(false)?;
    player.SetSource(None)
}

pub struct Media {
    player: MediaPlayer,
    calls: Vec<Silence>,
    source: MediaSource,
    shared: Arc<Shared>,
    pub details: Details,
    /// The file of the picture of the album, as the sound carries it.
    art: Vec<u8>,
}

impl Drop for Media {
    fn drop(&mut self) {
        self.shared.closed.store(true, Ordering::Relaxed);
        let (player, source) = (self.player.clone(), self.source.clone());
        let calls = std::mem::take(&mut self.calls);
        // A late word about this file must not reach the next one.
        let settled = self.shared.opened.load(Ordering::Acquire) && !self.failed();
        // Closing waits for the threads of the player. The window does not.
        std::thread::spawn(move || {
            let kept = settled
                && retire(&player, &calls).is_ok()
                && IDLE.lock().is_ok_and(|mut idle| {
                    let room = idle.len() < IDLE_MOST;
                    if room {
                        idle.push(player.clone());
                    }
                    room
                });
            if !kept {
                let _ = player.Close();
            }
            let _ = source.Close();
        });
    }
}

/// The player lives in the multithreaded apartment, also after the worker
/// that opened it is gone.
fn apartment() -> io::Result<()> {
    static KEPT: OnceLock<bool> = OnceLock::new();
    if *KEPT.get_or_init(|| unsafe { CoIncrementMTAUsage() }.is_ok()) {
        Ok(())
    } else {
        Err(io::Error::other("COM is unavailable"))
    }
}

fn refused() -> io::Error {
    io::ErrorKind::Unsupported.into()
}

pub fn is_sound(path: &Path) -> bool {
    kind(path) == Some(Kind::Audio)
}

/// The picture of the album that a sound carries, or one out of a video, without
/// a player.
pub fn cover(item: &Item, edge: u32, cancelled: impl Fn() -> bool) -> io::Result<image::Thumbnail> {
    image::check_cancelled(&cancelled)?;
    let (kind, mime) = format(item.path()).ok_or_else(refused)?;
    if kind == Kind::Video {
        return still::still(item, edge, cancelled);
    }
    let bitmap = read_item(item, |file| {
        apartment()?;
        let (_, art) = tags::read(file, mime)?;
        image::check_cancelled(&cancelled)?;
        guarded(|| image::carried(&art, edge))
    })?;
    Ok(image::Thumbnail {
        bitmap,
        encoding: image::Encoding::default(),
    })
}

/// Opens the file and stays paused at its start. `notify` is called from
/// other threads when a picture, the end or a failure has to be shown.
pub fn open(
    item: &Item,
    cancelled: impl Fn() -> bool,
    notify: impl Fn() + Send + Sync + 'static,
) -> io::Result<Media> {
    let (kind, mime) = format(item.path()).ok_or_else(refused)?;
    read_item(item, |file| {
        apartment()?;
        let source = MediaSource::CreateFromStream(&stream::open(file)?, &HSTRING::from(mime))?;
        let play = MediaPlaybackItem::Create(&source)?;
        let idle = IDLE.lock().ok().and_then(|mut idle| idle.pop());
        let mut media = Media {
            player: idle.map_or_else(MediaPlayer::new, Ok)?,
            calls: Vec::new(),
            source,
            shared: Arc::default(),
            details: Details::default(),
            art: Vec::new(),
        };
        let player = &media.player;
        player.SetAutoPlay(false)?;
        // The last file may have changed them.
        player.SetVolume(1.)?;
        player.SetIsMuted(false)?;
        player.PlaybackSession()?.SetPlaybackRate(1.)?;
        // Neither the media keys nor the volume overlay belong to a preview.
        player.CommandManager()?.SetIsEnabled(false)?;
        let notify = Arc::new(notify);
        let tell = |shared: &Arc<Shared>| {
            let (shared, notify) = (shared.clone(), notify.clone());
            move || {
                if !shared.closed.load(Ordering::Relaxed)
                    && !shared.told.swap(true, Ordering::AcqRel)
                {
                    notify();
                }
            }
        };
        let shared = media.shared.clone();
        let calls = &mut media.calls;
        let token = player.MediaOpened(&TypedEventHandler::new(move |_, _| {
            shared.opened.store(true, Ordering::Release);
            Ok(())
        }))?;
        calls.push(Box::new(move |p| p.RemoveMediaOpened(token)));
        let (shared, say) = (media.shared.clone(), tell(&media.shared));
        let token = player.MediaFailed(&TypedEventHandler::new(move |_, _| {
            shared.failed.store(true, Ordering::Release);
            say();
            Ok(())
        }))?;
        calls.push(Box::new(move |p| p.RemoveMediaFailed(token)));
        let (shared, say) = (media.shared.clone(), tell(&media.shared));
        let token = player.MediaEnded(&TypedEventHandler::new(move |_, _| {
            shared.ended.store(true, Ordering::Release);
            say();
            Ok(())
        }))?;
        calls.push(Box::new(move |p| p.RemoveMediaEnded(token)));
        let say = tell(&media.shared);
        let session = player.PlaybackSession()?;
        let token = session.PlaybackStateChanged(&TypedEventHandler::new(move |_, _| {
            say();
            Ok(())
        }))?;
        calls.push(Box::new(move |p| {
            p.PlaybackSession()?.RemovePlaybackStateChanged(token)
        }));
        if kind == Kind::Video {
            player.SetIsVideoFrameServerEnabled(true)?;
            let (shared, say) = (media.shared.clone(), tell(&media.shared));
            let token = player.VideoFrameAvailable(&TypedEventHandler::new(
                move |player: windows::core::Ref<MediaPlayer>, _| {
                    if !shared.closed.load(Ordering::Relaxed)
                        && let Ok(mut frame) = shared.frame.lock()
                    {
                        frame.receive(player.ok()?)?;
                        drop(frame);
                        shared.seen.store(true, Ordering::Release);
                        say();
                    }
                    Ok(())
                },
            ))?;
            calls.push(Box::new(move |p| p.RemoveVideoFrameAvailable(token)));
            // The picture comes before the end of a jump or right after it.
            let (shared, say) = (media.shared.clone(), tell(&media.shared));
            let token = session.SeekCompleted(&TypedEventHandler::new(
                move |session: windows::core::Ref<MediaPlaybackSession>, _| {
                    if !shared.closed.load(Ordering::Relaxed)
                        && let Ok(mut frame) = shared.frame.lock()
                    {
                        frame.receive(&session.ok()?.MediaPlayer()?)?;
                        drop(frame);
                        shared.moving.store(false, Ordering::Release);
                        say();
                    }
                    Ok(())
                },
            ))?;
            calls.push(Box::new(move |p| {
                p.PlaybackSession()?.RemoveSeekCompleted(token)
            }));
        }
        player.SetSource(&play)?;
        let start = Instant::now();
        while !media.shared.opened.load(Ordering::Acquire) {
            image::check_cancelled(&cancelled)?;
            if media.shared.failed.load(Ordering::Acquire) || start.elapsed() > PATIENCE {
                return Err(refused());
            }
            std::thread::sleep(Duration::from_millis(3));
        }
        media.details = media.read_details(&play)?;
        let details = &media.details;
        if kind == Kind::Audio && details.sound.is_none()
            || kind == Kind::Video && details.video.is_none() && details.sound.is_none()
        {
            return Err(refused());
        }
        if kind == Kind::Video && details.video.is_none() {
            player.SetIsVideoFrameServerEnabled(false)?;
        }
        if kind == Kind::Audio {
            // A file without them is as good as any other.
            (media.details.tags, media.art) = tags::read(file, mime).unwrap_or_default();
        }
        Ok(media)
    })
}

/// "MP3" and "AAC" as Windows names them, without its long identifiers.
fn codec(subtype: &HSTRING) -> String {
    let name = subtype.to_string_lossy().to_ascii_uppercase();
    match name.as_str() {
        "H264" | "AVC1" => "H.264".into(),
        "HVC1" | "HEV1" => "HEVC".into(),
        "FLOAT" => "PCM".into(),
        _ if name.starts_with('{') => String::new(),
        _ => name,
    }
}

impl Media {
    /// The picture of the album, no larger than this. It is given only once.
    pub fn art(&mut self, edge: u32) -> Option<image::Bitmap> {
        let file = std::mem::take(&mut self.art);
        guarded(|| image::carried(&file, edge)).ok()
    }

    fn read_details(&self, play: &MediaPlaybackItem) -> io::Result<Details> {
        let session = self.player.PlaybackSession()?;
        let duration = span(session.NaturalDuration()?);
        let sound = play.AudioTracks()?.GetAt(0).and_then(|track| {
            let p = track.GetEncodingProperties()?;
            Ok(Sound {
                codec: codec(&p.Subtype()?),
                rate: p.SampleRate()?,
                bits: p.BitsPerSample()?,
                channels: p.ChannelCount()?,
            })
        });
        let (width, height) = (session.NaturalVideoWidth()?, session.NaturalVideoHeight()?);
        let pictures = play.VideoTracks()?;
        let video = pictures.GetAt(0).and_then(|track| {
            let p = track.GetEncodingProperties()?;
            let rate = p.FrameRate()?;
            let (up, down) = (rate.Numerator()?, rate.Denominator()?);
            Ok(Moving {
                codec: codec(&p.Subtype()?),
                width,
                height,
                rate: (up > 0 && down > 0).then(|| f64::from(up) / f64::from(down)),
            })
        });
        let video = video.ok().filter(|v| v.width > 0 && v.height > 0);
        Ok(Details {
            // An endless stream reports the largest number there is.
            duration: Some(duration).filter(|d| !d.is_zero() && d.as_secs() < 1_000_000),
            sound: sound.ok(),
            unseen: video.is_none() && pictures.Size()? > 0,
            video,
            tags: Tags::default(),
        })
    }

    /// Call before looking at the state after a notice.
    pub fn listen(&self) {
        self.shared.told.store(false, Ordering::Release);
        let done =
            self.shared.seen.load(Ordering::Acquire) && !self.shared.moving.load(Ordering::Acquire);
        self.rest(done && !self.playing());
    }

    /// A player that makes pictures wakes with every picture of the display,
    /// and takes a whole core while the display sleeps. One that makes none
    /// needs more than a second for a jump.
    fn rest(&self, on: bool) {
        let resting = &self.shared.resting;
        if resting.swap(on, Ordering::AcqRel) != on
            && self.player.SetIsVideoFrameServerEnabled(!on).is_err()
        {
            resting.store(!on, Ordering::Release);
        }
    }

    pub fn failed(&self) -> bool {
        self.shared.failed.load(Ordering::Acquire)
    }

    pub fn playing(&self) -> bool {
        let state = self
            .player
            .PlaybackSession()
            .and_then(|s| s.PlaybackState());
        // Buffering goes on by itself.
        matches!(
            state,
            Ok(MediaPlaybackState::Playing
                | MediaPlaybackState::Buffering
                | MediaPlaybackState::Opening)
        )
    }

    pub fn position(&self) -> Duration {
        let at = self.player.PlaybackSession().and_then(|s| s.Position());
        let at = at.map_or(Duration::ZERO, span);
        self.details.duration.map_or(at, |end| at.min(end))
    }

    /// At the end it starts over.
    pub fn play(&self) -> io::Result<()> {
        let ended = self.shared.ended.swap(false, Ordering::AcqRel);
        if let Some(end) = self.details.duration {
            if self.position() + Duration::from_millis(50) >= end {
                self.seek(Duration::ZERO)?;
            }
        } else if ended {
            // Windows does not move in a file of unknown length.
            let speed = self.speed();
            self.player.SetSource(&self.player.Source()?)?;
            self.set_speed(speed)?;
        }
        Ok(self.player.Play()?)
    }

    pub fn pause(&self) -> io::Result<()> {
        Ok(self.player.Pause()?)
    }

    pub fn seek(&self, to: Duration) -> io::Result<()> {
        let to = self.details.duration.map_or(to, |end| to.min(end));
        let ticks = i64::try_from(to.as_nanos() / 100).unwrap_or(i64::MAX);
        let session = self.player.PlaybackSession()?;
        self.rest(false);
        self.shared.seen.store(false, Ordering::Release);
        self.shared.moving.store(true, Ordering::Release);
        let moved = session.SetPosition(TimeSpan { Duration: ticks });
        if moved.is_err() {
            self.shared.moving.store(false, Ordering::Release);
        }
        Ok(moved?)
    }

    pub fn mute(&self, on: bool) -> io::Result<()> {
        Ok(self.player.SetIsMuted(on)?)
    }

    pub fn muted(&self) -> bool {
        self.player.IsMuted().unwrap_or(false)
    }

    pub fn volume(&self) -> f64 {
        self.player.Volume().unwrap_or(1.)
    }

    pub fn set_volume(&self, share: f64) -> io::Result<()> {
        Ok(self.player.SetVolume(share.clamp(0., 1.))?)
    }

    /// How fast it plays. The voices keep their pitch.
    pub fn speed(&self) -> f64 {
        let rate = self.player.PlaybackSession().and_then(|s| s.PlaybackRate());
        rate.unwrap_or(1.)
    }

    pub fn set_speed(&self, rate: f64) -> io::Result<()> {
        Ok(self.player.PlaybackSession()?.SetPlaybackRate(rate)?)
    }

    /// The picture of this moment as large as the video itself.
    pub fn still(&self) -> io::Result<image::Bitmap> {
        let video = self.details.video.as_ref().ok_or_else(refused)?;
        let frame = self.shared.frame.lock();
        let mut frame = frame.map_err(|_| io::ErrorKind::Other)?;
        Ok(frame.whole(&self.player, (video.width, video.height))?)
    }

    /// The size of the picture on screen. Every next picture has it. Its
    /// corners are rounded over `ground`.
    pub fn fit(&self, width: u32, height: u32, corner: u32, ground: u32) {
        if let Ok(mut frame) = self.shared.frame.lock()
            && frame.fit(width, height, corner, ground)
        {
            // A paused player sends no pictures by itself.
            let _ = frame.receive(&self.player);
        }
    }

    pub fn with_frame<T>(&self, show: impl FnOnce(&image::Bitmap) -> T) -> Option<T> {
        self.shared.frame.lock().ok()?.bitmap().map(show)
    }
}

fn span(time: TimeSpan) -> Duration {
    let ticks = u64::try_from(time.Duration).unwrap_or(0);
    Duration::new(ticks / 10_000_000, (ticks % 10_000_000) as u32 * 100)
}

#[cfg(test)]
mod tests;
