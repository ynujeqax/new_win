//! How loud every part of a sound is, for the bars under it.
use super::*;
use windows::{
    Win32::{
        Media::MediaFoundation::*,
        System::Com::StructuredStorage::{PropVariantClear, PropVariantToInt64},
    },
    core::Interface,
};

pub const BARS: usize = 178;
/// Longer sounds have a plain line. Reading them whole would take too long.
const LONGEST: i64 = 30 * 60 * 10_000_000;
const SOUND: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;

pub(super) struct Platform;

impl Platform {
    pub fn start() -> io::Result<Self> {
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) }?;
        Ok(Self)
    }
}

impl Drop for Platform {
    fn drop(&mut self) {
        let _ = unsafe { MFShutdown() };
    }
}

/// The loudest part is 1. Silence stays at 0.
pub fn wave(item: &Item, cancelled: impl Fn() -> bool) -> io::Result<Vec<f32>> {
    let (_, mime) = format(item.path()).ok_or_else(refused)?;
    read_item(item, |file| {
        apartment()?;
        let _platform = Platform::start()?;
        unsafe { read(file, mime, &cancelled) }
    })
}

/// Reads only this stream of the file. Media Foundation has to be started.
pub(super) unsafe fn reader(
    file: &File,
    mime: &str,
    attributes: Option<&IMFAttributes>,
    stream: u32,
) -> io::Result<IMFSourceReader> {
    unsafe {
        let bytes = MFCreateMFByteStreamOnStreamEx(&super::stream::open(file)?)?;
        if let Ok(about) = bytes.cast::<IMFAttributes>() {
            about.SetString(&MF_BYTESTREAM_CONTENT_TYPE, &HSTRING::from(mime))?;
        }
        let reader = MFCreateSourceReaderFromByteStream(&bytes, attributes)?;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(stream, true)?;
        Ok(reader)
    }
}

/// How long the file is, in units of 100 ns.
pub(super) unsafe fn length(reader: &IMFSourceReader) -> io::Result<i64> {
    unsafe {
        let whole = MF_SOURCE_READER_MEDIASOURCE.0 as u32;
        let mut length = reader.GetPresentationAttribute(whole, &MF_PD_DURATION)?;
        let duration = PropVariantToInt64(&length);
        let _ = PropVariantClear(&mut length);
        Ok(duration?)
    }
}

/// Media Foundation has to be started.
unsafe fn read(file: &File, mime: &str, cancelled: &impl Fn() -> bool) -> io::Result<Vec<f32>> {
    unsafe {
        let reader = reader(file, mime, None, SOUND)?;
        let wanted = MFCreateMediaType()?;
        wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        wanted.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        wanted.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        reader.SetCurrentMediaType(SOUND, None, &wanted)?;
        let duration = length(&reader)?;
        if !(1..=LONGEST).contains(&duration) {
            return Err(refused());
        }
        let format = reader.GetCurrentMediaType(SOUND)?;
        let second = i64::from(format.GetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND)?).max(1);
        let mut peaks = vec![0u16; BARS];
        loop {
            image::check_cancelled(cancelled)?;
            let (mut flags, mut time, mut sample) = (0, 0, None);
            reader.ReadSample(
                SOUND,
                0,
                None,
                Some(&mut flags),
                Some(&mut time),
                Some(&mut sample),
            )?;
            if let Some(sample) = sample {
                let buffer = sample.ConvertToContiguousBuffer()?;
                let (mut data, mut size) = (std::ptr::null_mut(), 0);
                buffer.Lock(&mut data, None, Some(&mut size))?;
                let sound = std::slice::from_raw_parts(data, size as usize);
                // About a millisecond at a time is finer than any bar.
                let step = (second as usize / 1000).max(2) & !1;
                for (n, part) in sound.chunks(step).enumerate() {
                    let at = time + (n * step) as i64 * 10_000_000 / second;
                    let bar = (at.clamp(0, duration - 1) * BARS as i64 / duration) as usize;
                    let loud = part
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|s| i16::from_le_bytes(*s).unsigned_abs())
                        .max();
                    peaks[bar] = peaks[bar].max(loud.unwrap_or(0));
                }
                buffer.Unlock()?;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
        }
        let loudest = f32::from(peaks.iter().copied().max().unwrap_or(0).max(1));
        Ok(peaks.iter().map(|p| f32::from(*p) / loudest).collect())
    }
}
