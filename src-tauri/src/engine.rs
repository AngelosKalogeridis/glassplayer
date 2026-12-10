//! Audio engine: gapless playback (including pure-Rust Opus decoding).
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
    Decoder, OutputStream, Sink, Source,
    source::{SeekError, UniformSourceIterator},
};
use std::{
    fs::File,
    io::{BufReader, Cursor, ErrorKind},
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
    codecs::CODEC_TYPE_OPUS,
    errors::Error as SymphoniaError,
    formats::{FormatOptions, FormatReader, SeekMode, SeekTo},
    io::{MediaSource, MediaSourceStream},
    meta::MetadataOptions,
    probe::Hint,
    units::Time,
};

/// Everything is converted to stereo at the device's sample rate before it is queued,
/// so the format never changes between songs.
const CHANNELS: u16 = 2;

/// Opus always decodes natively at 48 kHz (RFC 7845), max 120 ms per packet (5760 samples/ch).
const OPUS_SAMPLE_RATE: u32 = 48_000;
const OPUS_MAX_FRAME_SIZE: usize = 5760;

/// Files up to 64 MiB are buffered in memory so Windows never locks the file while
/// editing tags during playback. Larger files stream from disk to avoid high RAM use.
const IN_MEMORY_MAX_BYTES: u64 = 64 * 1024 * 1024;
const MAX_AUDIO_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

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

// ---------------------------------------------------------------- Opus decoder

/// Pure-Rust Opus `rodio::Source` backed by Symphonia's container demuxers
/// (Ogg, Matroska/WebM, MP4) and `opus-decoder` (RFC 8251).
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
    fn open(source: Box<dyn MediaSource>, ext: Option<&str>) -> Result<Self, String> {
        let mss = MediaSourceStream::new(source, Default::default());
        let mut hint = Hint::new();
        if let Some(e) = ext {
            hint.with_extension(e);
        }
        let probed = symphonia::default::get_probe()
            .format(
                &hint,
                mss,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .map_err(|e| e.to_string())?;
        let format = probed.format;

        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec == CODEC_TYPE_OPUS)
            .ok_or_else(|| "No Opus audio track found".to_string())?;

        let track_id = track.id;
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

// ---------------------------------------------------------------- sources

type BoxedSource = Box<dyn Source<Item = f32> + Send>;

pub struct Loaded {
    pub path: String,
    source: BoxedSource,
}

/// Reads and decodes a song (in memory up to 64 MiB so files aren't locked on Windows,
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

    let source: BoxedSource = if meta.len() <= IN_MEMORY_MAX_BYTES {
        let bytes: Arc<[u8]> = std::fs::read(path).map_err(|e| e.to_string())?.into();
        // Probe Opus first: rodio 0.20 can panic on Opus-in-MKV/WebM streams before returning Err.
        if let Ok(opus) = OpusSource::open(Box::new(Cursor::new(bytes.clone())), ext) {
            Box::new(UniformSourceIterator::new(opus, CHANNELS, rate))
        } else {
            let dec = Decoder::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
            Box::new(UniformSourceIterator::new(
                dec.convert_samples::<f32>(),
                CHANNELS,
                rate,
            ))
        }
    } else {
        let file = File::open(path).map_err(|e| e.to_string())?;
        if let Ok(opus) = OpusSource::open(Box::new(file), ext) {
            Box::new(UniformSourceIterator::new(opus, CHANNELS, rate))
        } else {
            let file = File::open(path).map_err(|e| e.to_string())?;
            let dec = Decoder::new(BufReader::new(file)).map_err(|e| e.to_string())?;
            Box::new(UniformSourceIterator::new(
                dec.convert_samples::<f32>(),
                CHANNELS,
                rate,
            ))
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
    fn load_track_decodes_real_opus_file_if_provided() {
        let Ok(path) = std::env::var("GLASSPLAYER_TEST_OPUS") else {
            return;
        };
        let mut loaded = load_track(&path, 48_000).expect("load_track failed");
        let mut count = 0usize;
        let mut max_abs = 0.0f32;
        for s in loaded.source.by_ref().take(48_000 * 2) {
            count += 1;
            max_abs = max_abs.max(s.abs());
        }
        assert!(count > 40_000, "too few samples decoded: {count}");
        assert!(max_abs > 0.05, "expected audible sine wave, max_abs={max_abs}");
        // Also verify seeking works
        let mut loaded2 = load_track(&path, 48_000).expect("load_track 2 failed");
        loaded2
            .source
            .try_seek(Duration::from_millis(500))
            .expect("seek failed");
        let after_seek: usize = loaded2.source.take(10_000).count();
        assert!(after_seek > 1000, "expected samples after seek, got {after_seek}");
    }
}
