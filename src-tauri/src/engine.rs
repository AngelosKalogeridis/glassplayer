//! Audio engine: gapless playback across all major audio formats.
//!
//! Decoding tiers:
//! 1. Pure-Rust Symphonia (`all` codecs + containers: MP3/MP2/MP1, FLAC, ALAC, AAC-LC,
//!    Vorbis, WAV/PCM/ADPCM, AIFF, CAF, M4A/MP4, OGG, WebM/MKV) + `opus1` (pure-Rust Opus).
//! 2. On Windows, native Media Foundation (`IMFSourceReader`) fallback for codecs outside
//!    Symphonia 0.5 (e.g. HE-AAC/AAC+, xHE-AAC, WMA, AC-3, or unusual MP4/M4A muxings).
//!
//! One thread owns the output device. The page talks to it with `Cmd`s and reads
//! `Shared` (position, "song ended", "moved on to the next song by itself").
//!
//! Gapless: while a song plays, the *next* song is already decoded and waiting in a
//! slot. A `LazyNext` source sits behind the playing song in the sink's queue and
//! starts reading from that slot the very instant the song before it ends, so there
//! is no gap. The slot can be refilled (or emptied) right up to that moment, so
//! reordering the queue while a song plays just works.

use opus1::{Channels as OpusChannels, OpusDecoder, SampleRate as OpusSampleRate};
use rodio::{
    OutputStream, Sink, Source,
    source::{SeekError, UniformSourceIterator},
};
use std::{
    fs::File,
    io::{Cursor, ErrorKind},
    path::Path,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{Receiver, RecvTimeoutError},
    },
    thread,
    time::Duration,
};
use symphonia::core::{
    audio::SampleBuffer,
    codecs::{CODEC_TYPE_NULL, CODEC_TYPE_OPUS, Decoder as SymDecoder, DecoderOptions},
    errors::Error as SymphoniaError,
    formats::{FormatOptions, FormatReader, SeekMode, SeekTo},
    io::{MediaSource, MediaSourceStream},
    meta::MetadataOptions,
    probe::Hint,
    units::{Duration as SymDuration, Time},
};

/// Everything is converted to stereo at the device's sample rate before it is queued,
/// so the format never changes between songs.
const CHANNELS: u16 = 2;

/// Opus always decodes natively at 48 kHz (RFC 7845), max 120 ms per packet (5760 samples/ch).
const OPUS_SAMPLE_RATE: u32 = 48_000;
const OPUS_MAX_FRAME_SIZE: usize = 5760;

/// Files up to 16 MiB are buffered in memory so Windows never locks typical tracks while
/// editing tags during playback. Larger lossless files stream from disk to keep RAM low.
const IN_MEMORY_MAX_BYTES: u64 = 16 * 1024 * 1024;
const MAX_AUDIO_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_CONSECUTIVE_DECODE_ERRORS: usize = 32;

fn lock_or_recover<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub enum Cmd {
    Play(String),
    /// The song that should follow the playing one (None: nothing, playback ends).
    SetNext(Option<String>),
    Pause,
    Resume,
    Stop,
    Volume(f32),
    Seek(f64),
}

#[derive(Default)]
pub struct Shared {
    pub pos_ms: AtomicU64,
    pub ended: AtomicBool,
    pub failed: AtomicBool,
    /// Set when the queue moved on to the preloaded song without being told to.
    pub advanced: Mutex<Option<String>>,
    now: Mutex<Option<String>>,
}

/// Downmixes interleaved multi-channel audio (`ch > 2`) cleanly into stereo `f32`.
/// For 1 or 2 channels, appends samples unchanged.
fn push_stereo_or_mono(dst: &mut Vec<f32>, samples: &[f32], ch: usize) {
    if ch <= 2 {
        dst.extend_from_slice(samples);
        return;
    }
    let frames = samples.len() / ch;
    dst.reserve(frames * 2);
    if ch == 6 {
        // Standard 5.1 layout: FL, FR, FC, LFE, BL, BR
        const SQRT_HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;
        const NORM: f32 = 0.65;
        for f in samples.as_chunks::<6>().0 {
            let l = ((f[0] + f[2] * SQRT_HALF + f[4] * SQRT_HALF) * NORM).clamp(-1.0, 1.0);
            let r = ((f[1] + f[2] * SQRT_HALF + f[5] * SQRT_HALF) * NORM).clamp(-1.0, 1.0);
            dst.push(l);
            dst.push(r);
        }
    } else {
        let scale = (2.0 / ch as f32).sqrt();
        for f in samples.chunks_exact(ch) {
            let mut l = 0.0f32;
            let mut r = 0.0f32;
            for (i, &s) in f.iter().enumerate() {
                if i % 2 == 0 {
                    l += s;
                } else {
                    r += s;
                }
            }
            dst.push((l * scale).clamp(-1.0, 1.0));
            dst.push((r * scale).clamp(-1.0, 1.0));
        }
    }
}

fn time_to_duration(t: Time) -> Option<Duration> {
    let secs = t.seconds as f64 + t.frac;
    if secs.is_finite() && secs >= 0.0 {
        Some(Duration::from_secs_f64(secs))
    } else {
        None
    }
}

fn probe_format(source: Box<dyn MediaSource>, ext: Option<&str>) -> Result<Box<dyn FormatReader>, String> {
    let mss = MediaSourceStream::new(source, Default::default());
    let mut hint = Hint::new();
    if let Some(e) = ext {
        hint.with_extension(e);
    }
    let opts = FormatOptions {
        enable_gapless: true,
        ..Default::default()
    };
    symphonia::default::get_probe()
        .format(&hint, mss, &opts, &MetadataOptions::default())
        .map(|p| p.format)
        .map_err(|e| e.to_string())
}

// ---------------------------------------------------------------- Opus decoder

/// Pure-Rust Opus `rodio::Source` backed by Symphonia's container demuxers
/// (Ogg, Matroska/WebM, MP4) and `opus1`.
struct OpusSource {
    format: Box<dyn FormatReader>,
    track_id: u32,
    decoder: OpusDecoder,
    channels: u16,
    output_gain: f32,
    duration: Option<Duration>,
    pcm: Vec<f32>,
    buf: Vec<f32>,
    buf_pos: usize,
    skip_samples: usize, // interleaved samples to discard (OpusHead pre-skip)
}

impl OpusSource {
    fn from_format(format: Box<dyn FormatReader>, track_id: u32) -> Result<Self, String> {
        let track = format
            .tracks()
            .iter()
            .find(|t| t.id == track_id)
            .ok_or_else(|| "Opus track disappeared".to_string())?;
        let params = &track.codec_params;

        // Parse RFC 7845 OpusHead header if present in extra_data.
        let (head_channels, pre_skip_frames, output_gain) =
            parse_opus_head(params.extra_data.as_deref());

        let channels = head_channels
            .or_else(|| params.channels.map(|c| c.count() as u16))
            .unwrap_or(2);
        let opus_ch = match channels {
            1 => OpusChannels::Mono,
            2 => OpusChannels::Stereo,
            _ => return Err(format!("Unsupported Opus channel count: {channels}")),
        };

        let pre_skip = pre_skip_frames
            .or_else(|| params.delay.map(|d| d as usize))
            .unwrap_or(0);

        let duration = params.n_frames.and_then(|n| {
            let secs = n as f64 / OPUS_SAMPLE_RATE as f64;
            if secs.is_finite() && secs >= 0.0 {
                Some(Duration::from_secs_f64(secs))
            } else {
                None
            }
        });

        let decoder = OpusDecoder::new(OpusSampleRate::Hz48000, opus_ch)
            .map_err(|e| format!("Opus init error: {e:?}"))?;
        let max_samples = OPUS_MAX_FRAME_SIZE * channels as usize;

        Ok(OpusSource {
            format,
            track_id,
            decoder,
            channels,
            output_gain,
            duration,
            pcm: vec![0.0; max_samples],
            buf: Vec::new(),
            buf_pos: 0,
            skip_samples: pre_skip.saturating_mul(channels as usize),
        })
    }

    fn refill(&mut self) -> bool {
        self.buf.clear();
        self.buf_pos = 0;

        loop {
            let packet = match self.format.next_packet() {
                Ok(p) => p,
                Err(SymphoniaError::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => {
                    return false;
                }
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset_state();
                    continue;
                }
                Err(_) => return false,
            };

            if packet.track_id() != self.track_id {
                continue;
            }

            let data = packet.buf();
            if data.is_empty() {
                continue;
            }

            let Ok(frames) = self.decoder.decode(data, OPUS_MAX_FRAME_SIZE, &mut self.pcm) else {
                continue;
            };

            let mut count = frames * self.channels as usize;
            if count == 0 {
                continue;
            }

            // Respect packet end trimming (padding) if signaled by the container.
            let trim = (packet.trim_end as usize).saturating_mul(self.channels as usize);
            count = count.saturating_sub(trim);

            let start = if self.skip_samples > 0 {
                let s = self.skip_samples.min(count);
                self.skip_samples -= s;
                s
            } else {
                0
            };

            if start >= count {
                continue;
            }

            let slice = &self.pcm[start..count];
            if (self.output_gain - 1.0).abs() > 1e-4 {
                self.buf
                    .extend(slice.iter().map(|&s| (s * self.output_gain).clamp(-1.0, 1.0)));
            } else {
                self.buf.extend_from_slice(slice);
            }
            return true;
        }
    }
}

/// Parses RFC 7845 `OpusHead` (`"OpusHead"`, version, channels, pre-skip, sample rate, output gain).
fn parse_opus_head(extra: Option<&[u8]>) -> (Option<u16>, Option<usize>, f32) {
    let Some(data) = extra else {
        return (None, None, 1.0);
    };
    if data.len() < 18 || &data[0..8] != b"OpusHead" {
        return (None, None, 1.0);
    }
    let ch = data[9] as u16;
    let pre_skip = u16::from_le_bytes([data[10], data[11]]) as usize;
    let gain_q78 = i16::from_le_bytes([data[16], data[17]]);
    let gain_db = (gain_q78 as f32 / 256.0).clamp(-24.0, 24.0);
    let gain = if gain_q78 == 0 {
        1.0
    } else {
        10f32.powf(gain_db / 20.0)
    };
    (Some(ch), Some(pre_skip), gain)
}

impl Iterator for OpusSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.buf_pos >= self.buf.len() && !self.refill() {
            return None;
        }
        let sample = self.buf[self.buf_pos];
        self.buf_pos += 1;
        Some(sample)
    }
}

impl Source for OpusSource {
    fn current_frame_len(&self) -> Option<usize> {
        let rem = self.buf.len().saturating_sub(self.buf_pos);
        (rem > 0).then_some(rem)
    }

    fn channels(&self) -> u16 {
        self.channels
    }

    fn sample_rate(&self) -> u32 {
        OPUS_SAMPLE_RATE
    }

    fn total_duration(&self) -> Option<Duration> {
        self.duration
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let time = Time::from(pos);
        let track_id = Some(self.track_id);
        let res = self
            .format
            .seek(SeekMode::Accurate, SeekTo::Time { time, track_id })
            .or_else(|_| {
                self.format
                    .seek(SeekMode::Coarse, SeekTo::Time { time, track_id })
            });
        match res {
            Ok(_) => {
                self.decoder.reset_state();
                self.buf.clear();
                self.buf_pos = 0;
                self.skip_samples = 0;
                Ok(())
            }
            Err(_) => Err(SeekError::NotSupported {
                underlying_source: "OpusSource",
            }),
        }
    }
}

// ---------------------------------------------------------------- Unified Symphonia f32 decoder

/// Direct Symphonia `f32` source supporting MP3/MP2/MP1, FLAC, ALAC, AAC-LC,
/// Vorbis, WAV/PCM/ADPCM, AIFF, CAF, M4A/MP4, OGG, and WebM/MKV.
struct SymphoniaSource {
    format: Box<dyn FormatReader>,
    track_id: u32,
    decoder: Box<dyn SymDecoder>,
    out_channels: u16,
    sample_rate: u32,
    duration: Option<Duration>,
    buf: Vec<f32>,
    buf_pos: usize,
}

impl SymphoniaSource {
    fn from_format(
        format: Box<dyn FormatReader>,
        track_id: u32,
        decoder: Box<dyn SymDecoder>,
    ) -> Result<Self, String> {
        let (init_rate, init_ch, duration) = {
            let track = format
                .tracks()
                .iter()
                .find(|t| t.id == track_id)
                .ok_or_else(|| "Audio track disappeared".to_string())?;
            let p = &track.codec_params;
            let dur = p
                .time_base
                .zip(p.n_frames)
                .and_then(|(tb, n)| time_to_duration(tb.calc_time(n)))
                .or_else(|| {
                    p.sample_rate.zip(p.n_frames).and_then(|(sr, n)| {
                        if sr > 0 {
                            Some(Duration::from_secs_f64(n as f64 / sr as f64))
                        } else {
                            None
                        }
                    })
                });
            let ch = p.channels.map(|c| c.count() as u16).unwrap_or(2).clamp(1, 2);
            (p.sample_rate.unwrap_or(44_100), ch, dur)
        };

        let mut src = SymphoniaSource {
            format,
            track_id,
            decoder,
            out_channels: init_ch,
            sample_rate: init_rate,
            duration,
            buf: Vec::new(),
            buf_pos: 0,
        };

        // Prime the first frame so we lock onto the real decoded sample rate & channel count
        // and catch unsupported codec profiles immediately (allowing OS fallback to run).
        if !src.refill() {
            return Err("Symphonia decoded no audio frames".into());
        }
        Ok(src)
    }

    fn refill(&mut self) -> bool {
        self.buf.clear();
        self.buf_pos = 0;
        let mut consecutive_errors = 0usize;

        loop {
            let packet = match self.format.next_packet() {
                Ok(p) => p,
                Err(SymphoniaError::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => {
                    return false;
                }
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(_) => return false,
            };

            if packet.track_id() != self.track_id {
                continue;
            }

            match self.decoder.decode(&packet) {
                Ok(decoded) => {
                    consecutive_errors = 0;
                    if decoded.frames() == 0 {
                        continue;
                    }
                    let spec = *decoded.spec();
                    let in_ch = spec.channels.count().max(1);
                    self.sample_rate = spec.rate.max(1);
                    self.out_channels = if in_ch == 1 { 1 } else { 2 };

                    let mut sample_buf =
                        SampleBuffer::<f32>::new(decoded.capacity() as SymDuration, spec);
                    sample_buf.copy_interleaved_ref(decoded);
                    push_stereo_or_mono(&mut self.buf, sample_buf.samples(), in_ch);
                    if !self.buf.is_empty() {
                        return true;
                    }
                }
                Err(SymphoniaError::DecodeError(_)) => {
                    consecutive_errors += 1;
                    if consecutive_errors > MAX_CONSECUTIVE_DECODE_ERRORS {
                        return false;
                    }
                }
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                }
                Err(_) => return false,
            }
        }
    }
}

impl Iterator for SymphoniaSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.buf_pos >= self.buf.len() && !self.refill() {
            return None;
        }
        let sample = self.buf[self.buf_pos];
        self.buf_pos += 1;
        Some(sample)
    }
}

impl Source for SymphoniaSource {
    fn current_frame_len(&self) -> Option<usize> {
        let rem = self.buf.len().saturating_sub(self.buf_pos);
        (rem > 0).then_some(rem)
    }

    fn channels(&self) -> u16 {
        self.out_channels
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        self.duration
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let target = match self.duration {
            Some(dur) if dur > Duration::from_millis(50) && pos >= dur => {
                dur.saturating_sub(Duration::from_millis(50))
            }
            _ => pos,
        };
        let time = Time::from(target);
        let track_id = Some(self.track_id);
        let res = self
            .format
            .seek(SeekMode::Accurate, SeekTo::Time { time, track_id })
            .or_else(|_| {
                self.format
                    .seek(SeekMode::Coarse, SeekTo::Time { time, track_id })
            });
        match res {
            Ok(_) => {
                self.decoder.reset();
                self.buf.clear();
                self.buf_pos = 0;
                Ok(())
            }
            Err(_) => Err(SeekError::NotSupported {
                underlying_source: "SymphoniaSource",
            }),
        }
    }
}

fn open_from_format(format: Box<dyn FormatReader>, rate: u32) -> Result<BoxedSource, String> {
    let mut candidates: Vec<(u32, symphonia::core::codecs::CodecType)> = Vec::new();
    if let Some(def) = format.default_track()
        && def.codec_params.codec != CODEC_TYPE_NULL
    {
        candidates.push((def.id, def.codec_params.codec));
    }
    for t in format.tracks() {
        if t.codec_params.codec != CODEC_TYPE_NULL && !candidates.iter().any(|(id, _)| *id == t.id)
        {
            candidates.push((t.id, t.codec_params.codec));
        }
    }

    // Prefer the first track we can instantiate a decoder for.
    for (track_id, codec) in candidates {
        if codec == CODEC_TYPE_OPUS {
            let mut opus = OpusSource::from_format(format, track_id)?;
            if !opus.refill() {
                return Err("Opus track produced no audio".into());
            }
            return Ok(Box::new(UniformSourceIterator::new(opus, CHANNELS, rate)));
        }
        let Some(track) = format.tracks().iter().find(|t| t.id == track_id) else {
            continue;
        };
        if let Ok(decoder) =
            symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default())
        {
            let sym = SymphoniaSource::from_format(format, track_id, decoder)?;
            return Ok(Box::new(UniformSourceIterator::new(sym, CHANNELS, rate)));
        }
    }

    Err("No supported audio track found".into())
}

fn open_symphonia_with_retry<F>(make_src: F, ext: Option<&str>, rate: u32) -> Result<BoxedSource, String>
where
    F: Fn() -> Result<Box<dyn MediaSource>, String>,
{
    let first = make_src()
        .and_then(|s| probe_format(s, ext))
        .and_then(|fmt| open_from_format(fmt, rate));
    if first.is_ok() || ext.is_none() {
        return first;
    }
    // Retry without extension hint in case the file extension doesn't match its container.
    make_src()
        .and_then(|s| probe_format(s, None))
        .and_then(|fmt| open_from_format(fmt, rate))
}

// ---------------------------------------------------------------- Windows Media Foundation fallback

#[cfg(windows)]
mod mf_decode {
    use super::{push_stereo_or_mono, Duration, SeekError, Source};
    use std::sync::{
        OnceLock,
        mpsc::{self, Receiver, SyncSender, TryRecvError},
    };
    use std::thread;
    use windows::{
        Win32::{
            Media::MediaFoundation::{
                IMFSourceReader, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND,
                MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_PD_DURATION, MF_SOURCE_READER_ALL_STREAMS,
                MF_SOURCE_READER_FIRST_AUDIO_STREAM, MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED,
                MF_SOURCE_READERF_ENDOFSTREAM, MF_VERSION, MFAudioFormat_Float, MFCreateMediaType,
                MFCreateSourceReaderFromURL, MFMediaType_Audio, MFSTARTUP_LITE, MFStartup,
            },
            System::{
                Com::{
                    COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize,
                    StructuredStorage::PROPVARIANT,
                },
            },
        },
        core::{GUID, HSTRING},
    };

    const MF_MEDIASOURCE_STREAM: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
    const MF_ALL_STREAMS: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
    const MF_SOURCE_READER_MEDIASOURCE_IDX: u32 = 0xFFFF_FFFF;

    static MF_INIT: OnceLock<Result<(), String>> = OnceLock::new();

    fn ensure_mf() -> Result<(), String> {
        MF_INIT
            .get_or_init(|| unsafe {
                MFStartup(MF_VERSION, MFSTARTUP_LITE).map_err(|e| e.to_string())
            })
            .clone()
    }

    enum MfCmd {
        Seek(Duration, mpsc::SyncSender<Result<(), ()>>),
        Stop,
    }

    struct MfInitInfo {
        channels: u16,
        sample_rate: u32,
        duration: Option<Duration>,
    }

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn init_reader(path: &str) -> Result<(IMFSourceReader, MfInitInfo, usize), String> {
        ensure_mf()?;
        let url = HSTRING::from(path);
        let reader =
            unsafe { MFCreateSourceReaderFromURL(&url, None) }.map_err(|e| e.to_string())?;
        unsafe {
            let _ = reader.SetStreamSelection(MF_ALL_STREAMS, false);
            reader
                .SetStreamSelection(MF_MEDIASOURCE_STREAM, true)
                .map_err(|e| e.to_string())?;

            let req = MFCreateMediaType().map_err(|e| e.to_string())?;
            req.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
                .map_err(|e| e.to_string())?;
            req.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)
                .map_err(|e| e.to_string())?;
            reader
                .SetCurrentMediaType(MF_MEDIASOURCE_STREAM, None, &req)
                .map_err(|e| e.to_string())?;

            let cur = reader
                .GetCurrentMediaType(MF_MEDIASOURCE_STREAM)
                .map_err(|e| e.to_string())?;
            let in_ch = cur
                .GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)
                .unwrap_or(2)
                .max(1) as usize;
            let sample_rate = cur
                .GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)
                .unwrap_or(44_100)
                .max(1);
            let out_ch = if in_ch == 1 { 1 } else { 2 };

            let duration = reader
                .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE_IDX, &MF_PD_DURATION)
                .ok()
                .and_then(|pv| u64::try_from(&pv).ok().or_else(|| i64::try_from(&pv).ok().map(|v| v.max(0) as u64)))
                .filter(|&hns| hns > 0)
                .map(|hns| Duration::from_nanos(hns.saturating_mul(100)));

            Ok((
                reader,
                MfInitInfo {
                    channels: out_ch,
                    sample_rate,
                    duration,
                },
                in_ch,
            ))
        }
    }

    pub fn probe_props(path: &str) -> Option<(f64, Option<u32>, Option<u32>)> {
        let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
        let _guard = ComGuard(com_ok);
        let (_reader, info, _in_ch) = init_reader(path).ok()?;
        let dur = info.duration.map(|d| d.as_secs_f64()).unwrap_or(0.0);
        Some((dur, Some(info.sample_rate), None))
    }

    pub struct MfSource {
        channels: u16,
        sample_rate: u32,
        duration: Option<Duration>,
        rx: Receiver<Option<Vec<f32>>>,
        cmd_tx: mpsc::Sender<MfCmd>,
        buf: Vec<f32>,
        buf_pos: usize,
        ended: bool,
    }

    impl MfSource {
        pub fn open(path: &str) -> Result<Self, String> {
            let path = path.to_string();
            let (init_tx, init_rx) = mpsc::sync_channel::<Result<MfInitInfo, String>>(1);
            let (data_tx, data_rx) = mpsc::sync_channel::<Option<Vec<f32>>>(8);
            let (cmd_tx, cmd_rx) = mpsc::channel::<MfCmd>();

            thread::spawn(move || {
                let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
                let _guard = ComGuard(com_ok);

                let (reader, info, mut in_ch) = match init_reader(&path) {
                    Ok(v) => v,
                    Err(e) => {
                        let _ = init_tx.send(Err(e));
                        return;
                    }
                };
                if init_tx.send(Ok(info)).is_err() {
                    return;
                }

                let mut eof = false;
                loop {
                    // Process any pending control commands first.
                    loop {
                        let cmd = if eof {
                            cmd_rx.recv().ok()
                        } else {
                            match cmd_rx.try_recv() {
                                Ok(c) => Some(c),
                                Err(TryRecvError::Empty) => None,
                                Err(TryRecvError::Disconnected) => return,
                            }
                        };
                        match cmd {
                            Some(MfCmd::Stop) => return,
                            Some(MfCmd::Seek(pos, ack)) => {
                                let ticks = (pos.as_nanos() / 100).min(i64::MAX as u128) as i64;
                                let pv = PROPVARIANT::from(ticks);
                                let res = unsafe {
                                    reader.SetCurrentPosition(&GUID::zeroed(), &pv)
                                };
                                eof = false;
                                let _ = ack.send(res.map_err(|_| ()));
                            }
                            None => break,
                        }
                    }

                    if eof {
                        continue;
                    }

                    let mut flags: u32 = 0;
                    let mut sample = None;
                    let read_res = unsafe {
                        reader.ReadSample(
                            MF_MEDIASOURCE_STREAM,
                            0,
                            None,
                            Some(&mut flags),
                            None,
                            Some(&mut sample),
                        )
                    };
                    if read_res.is_err() {
                        let _ = data_tx.send(None);
                        eof = true;
                        continue;
                    }

                    if (flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32) != 0
                        && let Ok(cur) = unsafe { reader.GetCurrentMediaType(MF_MEDIASOURCE_STREAM) }
                    {
                        in_ch = unsafe { cur.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS) }
                            .unwrap_or(in_ch as u32)
                            .max(1) as usize;
                    }

                    if let Some(smp) = sample
                        && let Ok(buf) = unsafe { smp.ConvertToContiguousBuffer() }
                    {
                        let mut ptr = std::ptr::null_mut();
                        let mut cur_len: u32 = 0;
                        if unsafe { buf.Lock(&mut ptr, None, Some(&mut cur_len)) }.is_ok() {
                            let byte_len = cur_len as usize;
                            let f32_count = byte_len / 4;
                            let mut raw = Vec::with_capacity(f32_count);
                            if !ptr.is_null() && f32_count > 0 {
                                let bytes =
                                    unsafe { std::slice::from_raw_parts(ptr as *const u8, f32_count * 4) };
                                for &chunk in bytes.as_chunks::<4>().0 {
                                    raw.push(f32::from_le_bytes(chunk));
                                }
                            }
                            let _ = unsafe { buf.Unlock() };

                            if !raw.is_empty() {
                                let mut out = Vec::new();
                                push_stereo_or_mono(&mut out, &raw, in_ch);
                                if !out.is_empty() && !send_with_cancel(&data_tx, Some(out), &cmd_rx)
                                {
                                    return;
                                }
                            }
                        }
                    }

                    if (flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
                        let _ = data_tx.send(None);
                        eof = true;
                    }
                }
            });

            let info = init_rx
                .recv()
                .map_err(|_| "Media Foundation worker failed to start".to_string())??;

            Ok(MfSource {
                channels: info.channels,
                sample_rate: info.sample_rate,
                duration: info.duration,
                rx: data_rx,
                cmd_tx,
                buf: Vec::new(),
                buf_pos: 0,
                ended: false,
            })
        }
    }

    fn send_with_cancel(
        tx: &SyncSender<Option<Vec<f32>>>,
        msg: Option<Vec<f32>>,
        cmd_rx: &Receiver<MfCmd>,
    ) -> bool {
        let mut pending = msg;
        loop {
            match tx.try_send(pending) {
                Ok(()) => return true,
                Err(mpsc::TrySendError::Disconnected(_)) => return false,
                Err(mpsc::TrySendError::Full(v)) => {
                    pending = v;
                    match cmd_rx.try_recv() {
                        Ok(MfCmd::Stop) | Err(TryRecvError::Disconnected) => return false,
                        Ok(MfCmd::Seek(_, ack)) => {
                            let _ = ack.send(Err(()));
                            return true;
                        }
                        Err(TryRecvError::Empty) => thread::sleep(Duration::from_millis(2)),
                    }
                }
            }
        }
    }

    impl Drop for MfSource {
        fn drop(&mut self) {
            let _ = self.cmd_tx.send(MfCmd::Stop);
        }
    }

    impl Iterator for MfSource {
        type Item = f32;

        fn next(&mut self) -> Option<f32> {
            if self.ended {
                return None;
            }
            while self.buf_pos >= self.buf.len() {
                match self.rx.recv() {
                    Ok(Some(chunk)) => {
                        self.buf = chunk;
                        self.buf_pos = 0;
                    }
                    Ok(None) | Err(_) => {
                        self.ended = true;
                        return None;
                    }
                }
            }
            let s = self.buf[self.buf_pos];
            self.buf_pos += 1;
            Some(s)
        }
    }

    impl Source for MfSource {
        fn current_frame_len(&self) -> Option<usize> {
            let rem = self.buf.len().saturating_sub(self.buf_pos);
            (rem > 0).then_some(rem)
        }

        fn channels(&self) -> u16 {
            self.channels
        }

        fn sample_rate(&self) -> u32 {
            self.sample_rate
        }

        fn total_duration(&self) -> Option<Duration> {
            self.duration
        }

        fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
            // Drain buffered pre-seek chunks so the worker isn't blocked on sync_channel.
            while self.rx.try_recv().is_ok() {}
            let (ack_tx, ack_rx) = mpsc::sync_channel(1);
            if self.cmd_tx.send(MfCmd::Seek(pos, ack_tx)).is_err() {
                return Err(SeekError::NotSupported {
                    underlying_source: "MfSource",
                });
            }
            // Keep draining while waiting for ack in case a chunk was in-flight.
            loop {
                match ack_rx.try_recv() {
                    Ok(Ok(())) => {
                        while self.rx.try_recv().is_ok() {}
                        self.buf.clear();
                        self.buf_pos = 0;
                        self.ended = false;
                        return Ok(());
                    }
                    Ok(Err(())) | Err(TryRecvError::Disconnected) => {
                        return Err(SeekError::NotSupported {
                            underlying_source: "MfSource",
                        });
                    }
                    Err(TryRecvError::Empty) => {
                        let _ = self.rx.try_recv();
                        thread::sleep(Duration::from_millis(1));
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- sources

type BoxedSource = Box<dyn Source<Item = f32> + Send>;

pub struct Loaded {
    pub path: String,
    source: BoxedSource,
}

/// Probes basic audio properties (`duration`, `sample_rate`, `bitrate_kbps`) using Symphonia
/// (and Media Foundation on Windows) as a fallback when `lofty` can't parse a container.
pub fn probe_audio_props(path: &str) -> Option<(f64, Option<u32>, Option<u32>)> {
    let ext = Path::new(path).extension().and_then(|e| e.to_str());
    let file = File::open(path).ok()?;
    let format = probe_format(Box::new(file), ext)
        .or_else(|_| File::open(path).map_err(|e| e.to_string()).and_then(|f| probe_format(Box::new(f), None)));

    if let Ok(fmt) = format {
        let track = fmt
            .default_track()
            .filter(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .or_else(|| fmt.tracks().iter().find(|t| t.codec_params.codec != CODEC_TYPE_NULL));
        if let Some(t) = track {
            let p = &t.codec_params;
            let rate = if p.codec == CODEC_TYPE_OPUS {
                Some(OPUS_SAMPLE_RATE)
            } else {
                p.sample_rate
            };
            let dur = p
                .time_base
                .zip(p.n_frames)
                .and_then(|(tb, n)| time_to_duration(tb.calc_time(n)))
                .or_else(|| {
                    rate.zip(p.n_frames).and_then(|(sr, n)| {
                        (sr > 0).then(|| Duration::from_secs_f64(n as f64 / sr as f64))
                    })
                })
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0);
            let bitrate = if dur > 0.0 {
                std::fs::metadata(path)
                    .ok()
                    .map(|m| ((m.len() as f64 * 8.0) / dur / 1000.0).round() as u32)
            } else {
                None
            };
            return Some((dur, rate, bitrate));
        }
    }

    #[cfg(windows)]
    {
        if let Some(props) = mf_decode::probe_props(path) {
            return Some(props);
        }
    }
    None
}

/// Verifies that an audio file opens cleanly and decodes real PCM samples.
/// Used before swapping a newly-tagged temp file over the user's original audio file.
pub fn verify_playable(path: &str) -> Result<(), String> {
    let mut loaded = load_track(path, 48_000)?;
    let n = loaded.source.by_ref().take(1024).count();
    if n == 0 {
        return Err("Edited file decoded zero audio samples".into());
    }
    Ok(())
}

/// Reads and decodes a song (in memory up to 16 MiB so files aren't locked on Windows,
/// streamed from disk for very large files) and converts it to the fixed output format.
pub fn load_track(path: &str, rate: u32) -> Result<Loaded, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("Not a regular audio file".into());
    }
    if meta.len() > MAX_AUDIO_FILE_BYTES {
        return Err("Audio file exceeds maximum supported size".into());
    }

    let ext = Path::new(path).extension().and_then(|e| e.to_str());

    let primary = if meta.len() <= IN_MEMORY_MAX_BYTES {
        let bytes: Arc<[u8]> = std::fs::read(path).map_err(|e| e.to_string())?.into();
        open_symphonia_with_retry(
            || Ok(Box::new(Cursor::new(bytes.clone())) as Box<dyn MediaSource>),
            ext,
            rate,
        )
    } else {
        open_symphonia_with_retry(
            || {
                File::open(path)
                    .map(|f| Box::new(f) as Box<dyn MediaSource>)
                    .map_err(|e| e.to_string())
            },
            ext,
            rate,
        )
    };

    let source = match primary {
        Ok(src) => src,
        Err(primary_err) => {
            #[cfg(windows)]
            {
                match mf_decode::MfSource::open(path) {
                    Ok(mf) => Box::new(UniformSourceIterator::new(mf, CHANNELS, rate)),
                    Err(mf_err) => {
                        return Err(format!("{primary_err}; Media Foundation fallback: {mf_err}"));
                    }
                }
            }
            #[cfg(not(windows))]
            {
                return Err(primary_err);
            }
        }
    };

    Ok(Loaded {
        path: path.to_string(),
        source,
    })
}

type PendingSlot = Arc<Mutex<Option<Loaded>>>;

/// Sits in the sink's queue. When the source before it ends, it takes whatever is in
/// its slot and plays that, so the next song starts with no gap.
struct LazyNext {
    slot: PendingSlot,
    shared: Arc<Shared>,
    announce: bool, // tell the page that we moved on by ourselves
    rate: u32,
    inner: Option<BoxedSource>,
    started: bool,
}

impl LazyNext {
    fn new(slot: PendingSlot, shared: Arc<Shared>, announce: bool, rate: u32) -> Self {
        LazyNext {
            slot,
            shared,
            announce,
            rate,
            inner: None,
            started: false,
        }
    }
}

impl Iterator for LazyNext {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        if !self.started {
            self.started = true;
            let loaded = lock_or_recover(&self.slot).take();
            if let Some(l) = loaded {
                *lock_or_recover(&self.shared.now) = Some(l.path.clone());
                if self.announce {
                    *lock_or_recover(&self.shared.advanced) = Some(l.path.clone());
                }
                self.inner = Some(l.source);
            }
        }
        self.inner.as_mut()?.next()
    }
}

impl Source for LazyNext {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> u16 {
        CHANNELS
    }
    fn sample_rate(&self) -> u32 {
        self.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        match self.inner.as_mut() {
            Some(s) => s.try_seek(pos),
            None => Ok(()),
        }
    }
}

// ---------------------------------------------------------------- player

struct Pending {
    slot: PendingSlot,
    path: Option<String>,
}

pub struct Player {
    rate: u32,
    shared: Arc<Shared>,
    make_sink: Box<dyn Fn() -> Option<Sink> + Send>,
    sink: Option<Sink>,
    volume: f32,
    pending: Pending,
    want_gen: Arc<AtomicU64>,
    last_now: Option<String>,
}

impl Player {
    pub fn new(
        rate: u32,
        shared: Arc<Shared>,
        make_sink: Box<dyn Fn() -> Option<Sink> + Send>,
    ) -> Self {
        Player {
            rate,
            shared,
            make_sink,
            sink: None,
            volume: 1.0,
            pending: Pending {
                slot: Arc::new(Mutex::new(None)),
                path: None,
            },
            want_gen: Arc::new(AtomicU64::new(0)),
            last_now: None,
        }
    }

    pub fn handle(&mut self, cmd: Cmd) {
        self.maintain();
        match cmd {
            Cmd::Play(p) => self.play(&p),
            Cmd::SetNext(p) => self.set_next(p),
            Cmd::Pause => {
                if let Some(s) = &self.sink {
                    s.pause();
                }
            }
            Cmd::Resume => {
                if let Some(s) = &self.sink {
                    s.play();
                }
            }
            Cmd::Stop => self.stop(),
            Cmd::Volume(v) => {
                if v.is_finite() {
                    self.volume = v.clamp(0.0, 1.0);
                    if let Some(s) = &self.sink {
                        s.set_volume(self.volume);
                    }
                }
            }
            Cmd::Seek(secs) => self.seek(secs),
        }
    }

    /// Called every ~100 ms: queue housekeeping and position for the page.
    pub fn tick(&mut self) {
        self.maintain();
        let Some(sink) = &self.sink else { return };
        let now = lock_or_recover(&self.shared.now).clone();
        let pos = if now != self.last_now {
            // a new song just started by itself; the sink's counter may lag a few ms
            self.last_now = now;
            0
        } else {
            sink.get_pos().as_millis() as u64
        };
        self.shared.pos_ms.store(pos, Ordering::Relaxed);
    }

    /// Keeps exactly one waiting `LazyNext` behind the playing song, and notices the end.
    fn maintain(&mut self) {
        let Some(sink) = &self.sink else { return };
        if sink.empty() {
            self.shared.ended.store(true, Ordering::Relaxed);
            self.sink = None;
            *lock_or_recover(&self.shared.now) = None;
            self.last_now = None;
            return;
        }
        if sink.len() < 2 {
            self.new_pending();
        }
    }

    fn new_pending(&mut self) {
        let slot: PendingSlot = Arc::new(Mutex::new(None));
        self.want_gen.fetch_add(1, Ordering::SeqCst); // anything still loading is stale now
        self.pending = Pending {
            slot: slot.clone(),
            path: None,
        };
        if let Some(s) = &self.sink {
            s.append(LazyNext::new(slot, self.shared.clone(), true, self.rate));
        }
    }

    fn play(&mut self, path: &str) {
        if let Some(s) = self.sink.take() {
            s.stop();
        }
        self.want_gen.fetch_add(1, Ordering::SeqCst);
        let sh = &self.shared;
        sh.ended.store(false, Ordering::Relaxed);
        sh.failed.store(false, Ordering::Relaxed);
        sh.pos_ms.store(0, Ordering::Relaxed);
        *lock_or_recover(&sh.advanced) = None;
        *lock_or_recover(&sh.now) = None;
        self.last_now = None;

        let loaded = load_track(path, self.rate).ok();
        let sink = (self.make_sink)();
        let (Some(loaded), Some(sink)) = (loaded, sink) else {
            sh.failed.store(true, Ordering::Relaxed);
            return;
        };

        sink.set_volume(self.volume);
        let first: PendingSlot = Arc::new(Mutex::new(Some(loaded)));
        sink.append(LazyNext::new(first, self.shared.clone(), false, self.rate));
        self.sink = Some(sink);
        self.new_pending();
    }

    fn stop(&mut self) {
        self.want_gen.fetch_add(1, Ordering::SeqCst);
        if let Some(s) = self.sink.take() {
            s.stop();
        }
        self.shared.pos_ms.store(0, Ordering::Relaxed);
        *lock_or_recover(&self.shared.now) = None;
        self.last_now = None;
    }

    fn set_next(&mut self, path: Option<String>) {
        if self.sink.is_none() || self.pending.path == path {
            return;
        }
        self.pending.path = path.clone();
        *lock_or_recover(&self.pending.slot) = None;
        let generation = self.want_gen.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(p) = path {
            self.spawn_load(p, generation);
        }
    }

    fn spawn_load(&self, path: String, generation: u64) {
        let slot = self.pending.slot.clone();
        let want = self.want_gen.clone();
        let rate = self.rate;
        thread::spawn(move || {
            if let Ok(loaded) = load_track(&path, rate)
                && want.load(Ordering::SeqCst) == generation
            {
                *lock_or_recover(&slot) = Some(loaded);
            }
        });
    }

    fn seek(&mut self, secs: f64) {
        if !secs.is_finite() {
            return;
        }
        let Some(s) = &self.sink else { return };
        // mute while seeking so the jump doesn't click
        let was_paused = s.is_paused();
        s.set_volume(0.0);
        if !was_paused {
            s.pause();
        }
        let _ = s.try_seek(Duration::from_secs_f64(secs.max(0.0)));
        if !was_paused {
            s.play();
            thread::sleep(Duration::from_millis(15));
        }
        s.set_volume(self.volume);
    }
}

// ---------------------------------------------------------------- thread

/// The sample rate the default output device runs at (what rodio mixes at).
pub fn device_rate() -> u32 {
    use rodio::cpal::traits::{DeviceTrait, HostTrait};
    rodio::cpal::default_host()
        .default_output_device()
        .and_then(|d| d.default_output_config().ok())
        .map(|c| c.sample_rate().0)
        .unwrap_or(44100)
}

/// Starts the audio thread.
pub fn spawn(shared: Arc<Shared>, rx: Receiver<Cmd>) {
    thread::spawn(move || {
        let Ok((_stream, handle)) = OutputStream::try_default() else {
            // no sound device: report every attempt to play as a failure
            for cmd in rx {
                if matches!(cmd, Cmd::Play(_)) {
                    shared.failed.store(true, Ordering::Relaxed);
                }
            }
            return;
        };
        let mut player = Player::new(
            device_rate(),
            shared,
            Box::new(move || Sink::try_new(&handle).ok()),
        );
        loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(cmd) => player.handle(cmd),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            player.tick();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_opus_head_reads_channels_preskip_and_gain() {
        let mut head = Vec::new();
        head.extend_from_slice(b"OpusHead");
        head.push(1); // version
        head.push(2); // channels
        head.extend_from_slice(&312u16.to_le_bytes()); // pre-skip
        head.extend_from_slice(&48_000u32.to_le_bytes()); // input sample rate
        head.extend_from_slice(&0i16.to_le_bytes()); // output gain 0 dB
        head.push(0); // channel mapping

        let (ch, pre_skip, gain) = parse_opus_head(Some(&head));
        assert_eq!(ch, Some(2));
        assert_eq!(pre_skip, Some(312));
        assert_eq!(gain, 1.0);
    }

    #[test]
    fn downmix_to_stereo_handles_5_1_cleanly() {
        let frame = [0.5f32, -0.5, 0.25, 0.1, 0.2, -0.2];
        let mut out = Vec::new();
        push_stereo_or_mono(&mut out, &frame, 6);
        assert_eq!(out.len(), 2);
        assert!(out[0].abs() <= 1.0 && out[1].abs() <= 1.0);
        assert!(out[0] > 0.0);
        assert!(out[1] < 0.0);
    }

    #[test]
    fn opus_decoder_decodes_silence_packet() {
        let mut dec =
            OpusDecoder::new(OpusSampleRate::Hz48000, OpusChannels::Stereo).expect("decoder init");
        // Valid 20ms stereo CELT silence/DTX packet (TOC 0xFC: 48kHz, 20ms, stereo, 1 frame)
        let packet = [0xFCu8, 0xFF, 0xFE];
        let mut pcm = vec![0.0f32; OPUS_MAX_FRAME_SIZE * 2];
        let frames = dec
            .decode(&packet, OPUS_MAX_FRAME_SIZE, &mut pcm)
            .expect("decode");
        assert_eq!(frames, 960);
    }

    #[test]
    fn load_track_decodes_real_files_if_provided() {
        let Ok(paths) = std::env::var("GLASSPLAYER_TEST_AUDIO") else {
            return;
        };
        for path in paths.split(';').filter(|p| !p.trim().is_empty()) {
            let mut loaded = load_track(path, 48_000)
                .unwrap_or_else(|e| panic!("load_track failed for {path}: {e}"));
            let mut count = 0usize;
            let mut max_abs = 0.0f32;
            for s in loaded.source.by_ref().take(48_000 * 2) {
                count += 1;
                max_abs = max_abs.max(s.abs());
            }
            assert!(count > 20_000, "{path}: too few samples decoded ({count})");
            assert!(
                max_abs > 0.02,
                "{path}: expected audible signal, max_abs={max_abs}"
            );

            // Verify seeking works too
            let mut loaded2 = load_track(path, 48_000)
                .unwrap_or_else(|e| panic!("load_track (seek) failed for {path}: {e}"));
            let _ = loaded2.source.try_seek(Duration::from_millis(400));
            let after_seek: usize = loaded2.source.take(4_000).count();
            assert!(
                after_seek > 500,
                "{path}: expected samples after seek, got {after_seek}"
            );
        }
    }
}
