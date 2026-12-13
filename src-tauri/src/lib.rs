use base64::{Engine, engine::general_purpose::STANDARD};
use lofty::{
    config::{ParseOptions, ParsingMode, WriteOptions},
    file::TaggedFile,
    id3::v2::{Id3v2Tag, Id3v2TagFlags},
    picture::Picture,
    prelude::*,
    probe::Probe,
    tag::{ItemKey, Tag, TagType},
};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;
use std::{
    collections::HashSet,
    io::{BufRead, BufReader, Read},
    net::IpAddr,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Sender},
    },
    thread,
    time::Duration,
};
use tauri::{
    Emitter, Manager, RunEvent, State, WindowEvent,
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
};
use url::Url;

mod engine;
mod smtc;
mod storage;
mod thumbs;

use engine::{Cmd, Shared};
use smtc::{Smtc, TrackMeta};
use storage::{Collections, Session, atomic_write, data_file, read_json, write_json};
use thumbs::{MAX_COVER_BYTES, get_or_build_thumb, load_picture_from_file, safe_mime};

const AUDIO_EXTS: [&str; 17] = [
    "mp3", "mp2", "flac", "wav", "ogg", "oga", "m4a", "m4b", "mp4", "aac", "opus", "aif", "aiff",
    "webm", "mka", "caf", "wma",
];
const MAX_LRC_BYTES: u64 = 2 * 1024 * 1024;
const MAX_HTTP_BYTES: u64 = 2 * 1024 * 1024;
const MAX_SCAN_DEPTH: usize = 32;
const MAX_SCAN_FILES: usize = 50_000;

static TEMP_SEQ: AtomicUsize = AtomicUsize::new(0);

fn lock_or_recover<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn safe_duration(secs: f64) -> Option<Duration> {
    if secs.is_finite() && secs >= 0.0 {
        Some(Duration::from_secs_f64(secs.min(3_153_600_000.0)))
    } else {
        None
    }
}

// ---------- Path & file safety helpers ----------
fn has_audio_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTS.contains(&e.to_lowercase().as_str()))
}

fn validate_audio_path(path: &str) -> Result<PathBuf, String> {
    if path.is_empty() || path.contains('\0') {
        return Err("Invalid file path".into());
    }
    if path.starts_with(r"\\.\") || path.starts_with(r"\\?\GLOBALROOT") {
        return Err("Device paths are not allowed".into());
    }
    let p = Path::new(path);
    if !has_audio_ext(p) {
        return Err("Unsupported audio file type".into());
    }
    let meta = std::fs::metadata(p).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("Path is not a regular file".into());
    }
    Ok(p.to_path_buf())
}

fn validate_dir_path(path: &str) -> Result<PathBuf, String> {
    if path.is_empty() || path.contains('\0') {
        return Err("Invalid folder path".into());
    }
    if path.starts_with(r"\\.\") || path.starts_with(r"\\?\GLOBALROOT") {
        return Err("Device paths are not allowed".into());
    }
    let p = Path::new(path);
    let meta = std::fs::metadata(p).map_err(|e| e.to_string())?;
    if !meta.is_dir() {
        return Err("Path is not a folder".into());
    }
    Ok(p.to_path_buf())
}

// Tags are always written as ID3v2.3 (UTF-16 text). lofty's default, ID3v2.4 with
// UTF-8, makes Windows Explorer stop showing the cover art after a save.
fn write_opts() -> WriteOptions {
    WriteOptions::default().use_id3v23(true)
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        s
    } else {
        &s[..s.floor_char_boundary(max_bytes)]
    }
}

/// Workaround for a lofty 0.21 bug where `Id3v1` writing calls `str::split_at(30)` / `split_at(28)`
/// without checking UTF-8 char boundaries, panicking on multibyte CJK/Unicode strings.
fn sanitize_id3v1(tagged: &mut TaggedFile) {
    let Some(tag) = tagged.tag_mut(TagType::Id3v1) else {
        return;
    };
    if let Some(v) = tag.title().map(|s| s.into_owned())
        && v.len() > 30
    {
        tag.set_title(truncate_utf8_bytes(&v, 30).to_string());
    }
    if let Some(v) = tag.artist().map(|s| s.into_owned())
        && v.len() > 30
    {
        tag.set_artist(truncate_utf8_bytes(&v, 30).to_string());
    }
    if let Some(v) = tag.album().map(|s| s.into_owned())
        && v.len() > 30
    {
        tag.set_album(truncate_utf8_bytes(&v, 30).to_string());
    }
    if let Some(v) = tag.comment().map(|s| s.into_owned())
        && v.len() > 28
    {
        tag.set_comment(truncate_utf8_bytes(&v, 28).to_string());
    }
    for key in [ItemKey::RecordingDate, ItemKey::Year] {
        if let Some(v) = tag.get_string(&key).map(|s| s.to_string())
            && v.len() > 4
        {
            tag.insert_text(key, truncate_utf8_bytes(&v, 4).to_string());
        }
    }
}

/// Workaround for a lofty 0.21 bug where `AttachedPictureFrame::as_bytes` with `use_id3v23(true)`
/// switches encoding to UTF-16 (`0x01`) but writes only a single `0x00` byte when `description`
/// is `None`, corrupting the `APIC` frame for ID3v2.3 parsers (lofty, ffmpeg, Windows Explorer).
fn sanitize_id3v2_pictures(tagged: &mut TaggedFile) {
    let Some(tag) = tagged.tag_mut(TagType::Id3v2) else {
        return;
    };
    let count = tag.picture_count() as usize;
    for i in 0..count {
        if let Some(pic) = tag.pictures().get(i).cloned()
            && pic.description().is_none()
        {
            let mut fixed = pic;
            fixed.set_description(Some(String::new()));
            tag.set_picture(i, fixed);
        }
    }
}

/// Saves tags safely by writing to a sibling temp copy, verifying that the edited file still
/// parses and decodes cleanly, and atomically swapping it over the original.
fn safe_save_tagged(tagged: &mut TaggedFile, path: &Path) -> Result<(), String> {
    sanitize_id3v1(tagged);
    sanitize_id3v2_pictures(tagged);
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("audio");
    let tmp = path.with_file_name(format!(".gp_tmp_{}_{seq}.{ext}", std::process::id()));

    std::fs::copy(path, &tmp).map_err(|e| e.to_string())?;
    // Save each tag explicitly: for Id3v2, convert through Id3v2Tag::from(tag) so lofty 0.21
    // properly emits Timestamp("TDRC") -> TYER under ID3v2.3 and never writes an illegal v2.4 footer.
    for tag in tagged.tags() {
        let save_res = if tag.tag_type() == TagType::Id3v2 {
            let mut v2: Id3v2Tag = tag.clone().into();
            v2.set_flags(Id3v2TagFlags {
                footer: false,
                ..*v2.flags()
            });
            v2.save_to_path(&tmp, write_opts())
        } else {
            tag.save_to_path(&tmp, write_opts())
        };
        if let Err(e) = save_res {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.to_string());
        }
    }

    // Verify the newly-written temp copy before touching the user's original file.
    let tmp_str = tmp.to_string_lossy().to_string();
    if let Err(e) = read_tagged(&tmp_str).and_then(|_| engine::verify_playable(&tmp_str)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!(
            "Refused to save because tag verification failed ({e}); original file left untouched"
        ));
    }

    // Atomically replace original, retrying briefly if Explorer/Defender holds a transient lock.
    let mut last_err = String::new();
    for attempt in 0..5 {
        match std::fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = e.to_string();
                if attempt < 4 {
                    thread::sleep(Duration::from_millis(60));
                }
            }
        }
    }
    let _ = std::fs::remove_file(&tmp);
    Err(format!(
        "Couldn't replace file (it may be open in another app: {last_err}); original file left untouched"
    ))
}

/// Repairs ID3v2.3 `APIC` frames corrupted by lofty 0.21's 1-byte UTF-16 null bug:
/// `[01] <mime>\0 <pic_type> [00] <JPEG|PNG|WebP|GIF magic>`.
/// Changing the encoding byte from `0x01` (UTF-16) to `0x00` (Latin-1) preserves the exact
/// frame length and losslessly restores both the tag and the embedded cover image.
fn find_broken_id3v23_apic_offsets(tag_bytes: &[u8]) -> Vec<usize> {
    if tag_bytes.len() < 10 || &tag_bytes[0..5] != b"ID3\x03\x00" {
        return Vec::new();
    }
    let flags = tag_bytes[5];
    // Synchsafe 28-bit ID3v2 tag body size
    if tag_bytes[6..10].iter().any(|&b| b >= 0x80) {
        return Vec::new();
    }
    let tag_size = ((tag_bytes[6] as usize) << 21)
        | ((tag_bytes[7] as usize) << 14)
        | ((tag_bytes[8] as usize) << 7)
        | (tag_bytes[9] as usize);
    let end = (10 + tag_size).min(tag_bytes.len());
    let mut pos = 10usize;
    // Skip ID3v2.3 extended header if present (bit 6)
    if (flags & 0x40) != 0 {
        if pos + 4 > end {
            return Vec::new();
        }
        let ext_len = u32::from_be_bytes([
            tag_bytes[pos],
            tag_bytes[pos + 1],
            tag_bytes[pos + 2],
            tag_bytes[pos + 3],
        ]) as usize;
        pos = pos.saturating_add(4 + ext_len);
    }

    let mut offsets = Vec::new();
    while pos + 10 <= end {
        let id = &tag_bytes[pos..pos + 4];
        if id == [0, 0, 0, 0] {
            break;
        }
        if !id.iter().all(|&b| b.is_ascii_uppercase() || b.is_ascii_digit()) {
            break;
        }
        let frame_size = u32::from_be_bytes([
            tag_bytes[pos + 4],
            tag_bytes[pos + 5],
            tag_bytes[pos + 6],
            tag_bytes[pos + 7],
        ]) as usize;
        let body_start = pos + 10;
        let body_end = body_start.saturating_add(frame_size);
        if frame_size == 0 || body_end > end {
            break;
        }
        if id == b"APIC" && frame_size >= 8 && tag_bytes[body_start] == 0x01 {
            // Find NUL terminator of ASCII MIME string
            let body = &tag_bytes[body_start..body_end];
            if let Some(mime_end) = body[1..].iter().position(|&b| b == 0) {
                let pic_type_idx = 1 + mime_end + 1;
                let desc_idx = pic_type_idx + 1;
                let img_idx = desc_idx + 1;
                if img_idx + 4 <= body.len() && body[desc_idx] == 0x00 {
                    let magic = &body[img_idx..img_idx + 4];
                    let is_image = magic.starts_with(&[0xFF, 0xD8, 0xFF])
                        || magic == b"\x89PNG"
                        || magic == b"RIFF"
                        || magic == b"GIF8";
                    if is_image {
                        offsets.push(body_start);
                    }
                }
            }
        }
        pos = body_end;
    }
    offsets
}

fn repair_broken_id3v23_apic(path: &Path) -> bool {
    use std::io::{Seek, SeekFrom, Write};
    let Ok(mut f) = std::fs::OpenOptions::new().read(true).write(true).open(path) else {
        return false;
    };
    let mut head = [0u8; 10];
    if f.read_exact(&mut head).is_err() || &head[0..5] != b"ID3\x03\x00" {
        return false;
    }
    if head[6..10].iter().any(|&b| b >= 0x80) {
        return false;
    }
    let tag_size = ((head[6] as usize) << 21)
        | ((head[7] as usize) << 14)
        | ((head[8] as usize) << 7)
        | (head[9] as usize);
    // Cap header buffer to 16 MiB so corrupted sizes never over-allocate
    if tag_size == 0 || tag_size > 16 * 1024 * 1024 {
        return false;
    }
    let mut buf = vec![0u8; 10 + tag_size];
    buf[..10].copy_from_slice(&head);
    if f.read_exact(&mut buf[10..]).is_err() {
        return false;
    }
    let offsets = find_broken_id3v23_apic_offsets(&buf);
    if offsets.is_empty() {
        return false;
    }
    for off in offsets {
        if f.seek(SeekFrom::Start(off as u64)).is_err() || f.write_all(&[0x00]).is_err() {
            return false;
        }
    }
    true
}

fn read_tagged(path: &str) -> Result<TaggedFile, String> {
    let valid = validate_audio_path(path)?;
    let opts = ParseOptions::new().parsing_mode(ParsingMode::Relaxed);
    if let Ok(t) = Probe::open(&valid)
        .map_err(|e| e.to_string())?
        .options(opts)
        .read()
    {
        return Ok(t);
    }

    // Auto-heal MP3 files with broken ID3v2.3 APIC UTF-16 null terminators from older versions.
    if repair_broken_id3v23_apic(&valid)
        && let Ok(t) = Probe::open(&valid)
            .map_err(|e| e.to_string())?
            .options(opts)
            .read()
    {
        return Ok(t);
    }

    Probe::open(&valid)
        .map_err(|e| e.to_string())?
        .options(
            ParseOptions::new()
                .parsing_mode(ParsingMode::Relaxed)
                .read_properties(false),
        )
        .read()
        .map_err(|e| e.to_string())
}

fn parse_year_any(s: &str) -> Option<u32> {
    let mut digits = String::with_capacity(4);
    for c in s.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
            if digits.len() == 4 {
                if let Ok(y) = digits.parse::<u32>()
                    && (1000..=9999).contains(&y)
                {
                    return Some(y);
                }
                digits.clear();
            }
        } else {
            digits.clear();
        }
    }
    None
}

fn extract_year_from_tag(tag: &Tag) -> Option<u32> {
    for key in [
        ItemKey::RecordingDate,
        ItemKey::Year,
        ItemKey::OriginalReleaseDate,
    ] {
        for val in tag.get_strings(&key) {
            if let Some(y) = parse_year_any(val) {
                return Some(y);
            }
        }
    }
    if let Some(y) = tag.year()
        && (1000..=9999).contains(&y)
    {
        return Some(y);
    }
    for item in tag.items() {
        if matches!(
            item.key(),
            ItemKey::RecordingDate | ItemKey::Year | ItemKey::OriginalReleaseDate
        ) && let Some(val) = item.value().text()
            && let Some(y) = parse_year_any(val)
        {
            return Some(y);
        }
    }
    None
}

fn extract_year_universal(tagged: &TaggedFile) -> Option<u32> {
    if let Some(t) = tagged.primary_tag()
        && let Some(y) = extract_year_from_tag(t)
    {
        return Some(y);
    }
    for t in tagged.tags() {
        if let Some(y) = extract_year_from_tag(t) {
            return Some(y);
        }
    }
    None
}

fn write_year_universal(tag: &mut Tag, year: Option<u32>) {
    tag.remove_key(&ItemKey::RecordingDate);
    tag.remove_key(&ItemKey::Year);
    tag.remove_key(&ItemKey::OriginalReleaseDate);
    if let Some(y) = year {
        if tag.tag_type() == TagType::Id3v2 {
            // In lofty 0.21, ItemKey::RecordingDate converts into Frame::Timestamp("TDRC"),
            // which ID3v2.3 serialization properly emits as a valid TYER frame.
            tag.insert_text(ItemKey::RecordingDate, y.to_string());
        } else {
            tag.set_year(y);
            if extract_year_from_tag(tag).is_none() {
                tag.insert_text(ItemKey::Year, y.to_string());
            }
        }
    }
}

// ---------- App States ----------
struct Audio {
    tx: Mutex<Sender<Cmd>>,
    shared: Arc<Shared>,
}

struct TrayState {
    close_to_tray: AtomicBool,
    quitting: AtomicBool,
    window_visible: AtomicBool,
}

struct StartupFiles(Mutex<Vec<String>>);

struct DownloadState {
    active_pid: Mutex<Option<u32>>,
    cancelled: AtomicBool,
}

impl Default for DownloadState {
    fn default() -> Self {
        Self {
            active_pid: Mutex::new(None),
            cancelled: AtomicBool::new(false),
        }
    }
}

struct ThumbDir(PathBuf);

fn send(state: &State<Audio>, cmd: Cmd) {
    let _ = lock_or_recover(&state.tx).send(cmd);
}

fn update_smtc_playback(smtc: &State<Smtc>, playing: bool, pos_secs: f64) {
    let pos = safe_duration(pos_secs).unwrap_or(Duration::ZERO);
    smtc.set_playback(playing, pos);
}

// ---------- Playback commands ----------
#[tauri::command]
fn play(state: State<Audio>, smtc: State<Smtc>, path: String) -> Result<(), String> {
    validate_audio_path(&path)?;
    send(&state, Cmd::Play(path));
    update_smtc_playback(&smtc, true, 0.0);
    Ok(())
}

#[tauri::command]
fn set_next(state: State<Audio>, path: Option<String>) {
    let valid = path.filter(|p| validate_audio_path(p).is_ok());
    send(&state, Cmd::SetNext(valid));
}

#[tauri::command]
fn set_close_to_tray(tray: State<TrayState>, enabled: bool) {
    tray.close_to_tray.store(enabled, Ordering::Relaxed);
}

#[tauri::command]
fn take_startup_files(files: State<StartupFiles>) -> Vec<String> {
    std::mem::take(&mut *lock_or_recover(&files.0))
}

#[tauri::command]
fn update_smtc_modes(smtc: State<Smtc>, shuffle: bool, repeat: String) {
    smtc.set_modes(shuffle, &repeat);
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn update_smtc_meta(
    state: State<Audio>,
    smtc: State<Smtc>,
    title: String,
    artist: String,
    album: String,
    duration: f64,
    path: String,
    playing: Option<bool>,
    position: Option<f64>,
) {
    let cover_owned: Option<(Vec<u8>, &'static str)> = (|| {
        let tagged = read_tagged(&path).ok()?;
        let tag = tagged.primary_tag().or_else(|| tagged.first_tag())?;
        let pic = tag.pictures().first()?;
        if pic.data().len() > MAX_COVER_BYTES {
            return None;
        }
        let (_, ext) = safe_mime(pic.mime_type())?;
        Some((pic.data().to_vec(), ext))
    })();

    let dur = safe_duration(duration).unwrap_or(Duration::ZERO);
    let pos_secs = position
        .filter(|p| p.is_finite() && *p >= 0.0)
        .unwrap_or_else(|| state.shared.pos_ms.load(Ordering::Relaxed) as f64 / 1000.0);
    let pos = safe_duration(pos_secs).unwrap_or(Duration::ZERO);

    smtc.set_metadata(TrackMeta {
        title: &title,
        artist: &artist,
        album: &album,
        duration: dur,
        pos,
        playing: playing.unwrap_or(true),
        cover_bytes: cover_owned.as_ref().map(|(b, e)| (b.as_slice(), *e)),
    });
}

#[tauri::command]
fn pause(state: State<Audio>, smtc: State<Smtc>) {
    send(&state, Cmd::Pause);
    let pos = state.shared.pos_ms.load(Ordering::Relaxed) as f64 / 1000.0;
    update_smtc_playback(&smtc, false, pos);
}

#[tauri::command]
fn resume(state: State<Audio>, smtc: State<Smtc>) {
    send(&state, Cmd::Resume);
    let pos = state.shared.pos_ms.load(Ordering::Relaxed) as f64 / 1000.0;
    update_smtc_playback(&smtc, true, pos);
}

#[tauri::command]
fn stop(state: State<Audio>, smtc: State<Smtc>) {
    send(&state, Cmd::Stop);
    smtc.set_stopped();
}

#[tauri::command]
fn set_volume(state: State<Audio>, volume: f32) {
    if volume.is_finite() {
        send(&state, Cmd::Volume(volume));
    }
}

#[tauri::command]
fn seek(state: State<Audio>, smtc: State<Smtc>, seconds: f64, playing: Option<bool>) {
    if !seconds.is_finite() {
        return;
    }
    let clamped = seconds.max(0.0);
    send(&state, Cmd::Seek(clamped));
    update_smtc_playback(&smtc, playing.unwrap_or(true), clamped);
}

#[derive(Serialize)]
struct PlayState {
    pos: f64,
    ended: bool,
    failed: bool,
    advanced: Option<String>,
}

#[tauri::command]
fn get_state(state: State<Audio>) -> PlayState {
    let s = &state.shared;
    PlayState {
        pos: s.pos_ms.load(Ordering::Relaxed) as f64 / 1000.0,
        ended: s.ended.swap(false, Ordering::Relaxed),
        failed: s.failed.swap(false, Ordering::Relaxed),
        advanced: lock_or_recover(&s.advanced).take(),
    }
}

// ---------- Metadata & Artwork ----------
#[derive(Serialize, Clone)]
struct Meta {
    path: String,
    title: String,
    artist: String,
    album: String,
    duration: f64,
    year: Option<u32>,
    genre: Option<String>,
    track: Option<u32>,
    bitrate: Option<u32>,
    sample_rate: Option<u32>,
}

fn first_non_empty_tag_str<F>(tagged: &TaggedFile, get: F) -> Option<String>
where
    F: Fn(&Tag) -> Option<String>,
{
    if let Some(t) = tagged.primary_tag()
        && let Some(v) = get(t)
        && !v.trim().is_empty()
    {
        return Some(v.trim().to_string());
    }
    for t in tagged.tags() {
        if let Some(v) = get(t)
            && !v.trim().is_empty()
        {
            return Some(v.trim().to_string());
        }
    }
    None
}

fn meta_for(path: &str) -> Result<Meta, String> {
    let valid = validate_audio_path(path)?;
    let stem = valid
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();

    let Ok(tagged) = read_tagged(path) else {
        // Format not parsed by lofty (e.g. WebM/MKA/WMA/CAF or non-standard atoms):
        // probe duration/sample_rate via the audio engine so the file still imports & plays.
        let (duration, sample_rate, bitrate) =
            engine::probe_audio_props(path).unwrap_or((0.0, None, None));
        return Ok(Meta {
            path: path.to_string(),
            title: stem,
            artist: "Unknown artist".into(),
            album: "Unknown album".into(),
            duration,
            year: None,
            genre: None,
            track: None,
            bitrate,
            sample_rate,
        });
    };

    let props = tagged.properties();
    let mut duration = props.duration().as_secs_f64();
    let mut bitrate = props.audio_bitrate();
    let mut sample_rate = props.sample_rate();

    if (duration <= 0.0 || sample_rate.is_none())
        && let Some((p_dur, p_rate, p_br)) = engine::probe_audio_props(path)
    {
        if duration <= 0.0 && p_dur > 0.0 {
            duration = p_dur;
        }
        if sample_rate.is_none() {
            sample_rate = p_rate;
        }
        if bitrate.is_none() {
            bitrate = p_br;
        }
    }

    let year = extract_year_universal(&tagged);

    let title = first_non_empty_tag_str(&tagged, |t| t.title().map(|s| s.into_owned()))
        .unwrap_or(stem);
    let artist = first_non_empty_tag_str(&tagged, |t| t.artist().map(|s| s.into_owned()))
        .unwrap_or_else(|| "Unknown artist".into());
    let album = first_non_empty_tag_str(&tagged, |t| t.album().map(|s| s.into_owned()))
        .unwrap_or_else(|| "Unknown album".into());
    let genre = first_non_empty_tag_str(&tagged, |t| t.genre().map(|s| s.into_owned()));
    let track = tagged
        .primary_tag()
        .and_then(|t| t.track())
        .or_else(|| tagged.tags().iter().find_map(|t| t.track()));

    Ok(Meta {
        path: path.to_string(),
        title,
        artist,
        album,
        duration,
        year,
        genre,
        track,
        bitrate,
        sample_rate,
    })
}

#[derive(Serialize, Clone)]
struct ScanProgress {
    done: usize,
    total: usize,
}

fn scan_paths_parallel(app: Option<&tauri::AppHandle>, paths: &[String]) -> Vec<Meta> {
    let total = paths.len();
    let done = AtomicUsize::new(0);
    let report = app.is_some() && total >= 20;

    if report && let Some(h) = app {
        let _ = h.emit("scan-progress", ScanProgress { done: 0, total });
    }

    let metas: Vec<Meta> = paths
        .par_iter()
        .filter_map(|p| {
            let res = meta_for(p).ok();
            let n = done.fetch_add(1, Ordering::Relaxed) + 1;
            if report
                && (n.is_multiple_of(25) || n == total)
                && let Some(h) = app
            {
                let _ = h.emit("scan-progress", ScanProgress { done: n, total });
            }
            res
        })
        .collect();

    if report && let Some(h) = app {
        let _ = h.emit("scan-progress", ScanProgress { done: total, total });
    }
    metas
}

#[tauri::command]
fn read_meta(path: String) -> Result<Meta, String> {
    meta_for(&path)
}

#[tauri::command]
async fn read_metas(app: tauri::AppHandle, paths: Vec<String>) -> Result<Vec<Meta>, String> {
    tauri::async_runtime::spawn_blocking(move || scan_paths_parallel(Some(&app), &paths))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_cover(path: String) -> Option<String> {
    let tagged = read_tagged(&path).ok()?;
    for tag in tagged.tags() {
        if let Some(p) = tag.pictures().first() {
            if p.data().len() > MAX_COVER_BYTES {
                return None;
            }
            let (mime, _) = safe_mime(p.mime_type())?;
            return Some(format!(
                "data:{};base64,{}",
                mime,
                STANDARD.encode(p.data())
            ));
        }
    }
    None
}

#[tauri::command]
async fn get_thumb(thumbs: State<'_, ThumbDir>, path: String) -> Result<Option<String>, String> {
    let dir = thumbs.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        get_or_build_thumb(&dir, &path, || {
            let tagged = read_tagged(&path).ok()?;
            for tag in tagged.tags() {
                if let Some(p) = tag.pictures().first() {
                    let _ = safe_mime(p.mime_type())?;
                    return Some(p.data().to_vec());
                }
            }
            None
        })
    })
    .await
    .map_err(|e| e.to_string())
}

// ---------- Editing tags & cover art ----------
#[derive(Deserialize)]
struct MetaEdit {
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
    genre: Option<String>,
    year: Option<String>,
    track: Option<String>,
    cover_path: Option<String>,
    remove_cover: Option<bool>,
}

fn apply_edit_to_tag(
    tag: &mut Tag,
    e: &MetaEdit,
    resolved_year: Option<Option<u32>>,
    existing_year: Option<u32>,
    new_picture: Option<&Picture>,
) -> Result<(), String> {
    if let Some(v) = &e.title {
        let v = v.trim();
        if v.is_empty() {
            tag.remove_title();
        } else {
            tag.set_title(v.to_string());
        }
    }
    if let Some(v) = &e.artist {
        let v = v.trim();
        if v.is_empty() {
            tag.remove_artist();
        } else {
            tag.set_artist(v.to_string());
        }
    }
    if let Some(v) = &e.album {
        let v = v.trim();
        if v.is_empty() {
            tag.remove_album();
        } else {
            tag.set_album(v.to_string());
        }
    }
    if let Some(v) = &e.genre {
        let v = v.trim();
        if v.is_empty() {
            tag.remove_genre();
        } else {
            tag.set_genre(v.to_string());
        }
    }
    match resolved_year {
        Some(new_year) => write_year_universal(tag, new_year),
        None => write_year_universal(tag, existing_year),
    }
    if let Some(v) = &e.track {
        let v = v.trim();
        if v.is_empty() {
            tag.remove_track();
            tag.remove_key(&ItemKey::TrackTotal);
        } else {
            let clean = v.split('/').next().unwrap_or(v).trim();
            tag.set_track(
                clean
                    .parse::<u32>()
                    .map_err(|_| "The track number must be a number")?,
            );
        }
    }

    // Cover art updates apply only to tag containers that support embedded pictures (never ID3v1).
    if tag.tag_type() != TagType::Id3v1 {
        if e.remove_cover == Some(true) {
            while !tag.pictures().is_empty() {
                tag.remove_picture(0);
            }
        } else if let Some(pic) = new_picture {
            // Clear existing pictures (including PictureType::Other from ffmpeg/yt-dlp) so
            // the newly chosen cover cleanly replaces them instead of leaving duplicates.
            while !tag.pictures().is_empty() {
                tag.remove_picture(0);
            }
            tag.push_picture(pic.clone());
        }
    }
    Ok(())
}

fn apply_edit(path: &str, e: &MetaEdit, new_picture: Option<&Picture>) -> Result<(), String> {
    let valid = validate_audio_path(path)?;
    let mut tagged = read_tagged(path)?;
    let primary_kind = tagged.primary_tag_type();
    let existing_year = extract_year_universal(&tagged);

    let resolved_year: Option<Option<u32>> = match &e.year {
        Some(v) => {
            let v = v.trim();
            if v.is_empty() {
                Some(None)
            } else {
                let y = parse_year_any(v)
                    .or_else(|| v.parse::<u32>().ok())
                    .ok_or("The year must be a 4-digit number")?;
                Some(Some(y))
            }
        }
        None => None,
    };

    if tagged.primary_tag().is_none() {
        tagged.insert_tag(Tag::new(primary_kind));
    }

    let kinds: Vec<TagType> = tagged.tags().iter().map(|t| t.tag_type()).collect();
    if kinds.is_empty() {
        return Err("This file type can't hold tags".into());
    }
    for kind in kinds {
        if let Some(tag) = tagged.tag_mut(kind) {
            apply_edit_to_tag(tag, e, resolved_year, existing_year, new_picture)?;
        }
    }

    safe_save_tagged(&mut tagged, &valid)
}

#[tauri::command]
async fn write_meta(paths: Vec<String>, edit: MetaEdit) -> Result<Vec<Meta>, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<Vec<Meta>, String> {
        let new_picture = match &edit.cover_path {
            Some(cp) if !cp.trim().is_empty() => Some(load_picture_from_file(cp.trim())?),
            _ => None,
        };
        let mut out = Vec::new();
        for p in &paths {
            apply_edit(p, &edit, new_picture.as_ref()).map_err(|e| {
                let name = Path::new(p)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                format!("{name}: {e}")
            })?;
            out.push(meta_for(p)?);
        }
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------- Lyrics ----------
fn decode_text_bytes(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_le_bytes(c))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| u16::from_be_bytes(c))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(bytes)
        .trim_start_matches('\u{feff}')
        .to_string()
}

fn read_text(p: &Path) -> Option<String> {
    let meta = std::fs::metadata(p).ok()?;
    if !meta.is_file() || meta.len() > MAX_LRC_BYTES {
        return None;
    }
    let bytes = std::fs::read(p).ok()?;
    let text = decode_text_bytes(&bytes);
    if text.trim().is_empty() {
        None
    } else {
        Some(text)
    }
}

fn find_lrc_file(path: &str) -> Option<(PathBuf, String)> {
    let p = validate_audio_path(path).ok()?;
    let exact = p.with_extension("lrc");
    if let Some(t) = read_text(&exact) {
        return Some((exact, t));
    }
    let dir = p.parent()?;

    // Also look for `<metadata title>.lrc` or `<artist> - <title>.lrc` in the same folder.
    if let Ok(m) = meta_for(path) {
        let mut title_candidates = vec![m.title.trim().to_string()];
        if !m.artist.eq_ignore_ascii_case("unknown artist") {
            title_candidates.push(format!("{} - {}", m.artist.trim(), m.title.trim()));
        }
        for cand in title_candidates {
            if cand.is_empty() || cand.contains(['/', '\\', '\0']) {
                continue;
            }
            let by_title = dir.join(format!("{cand}.lrc"));
            if let Some(t) = read_text(&by_title) {
                return Some((by_title, t));
            }
        }
    }

    let prefix = format!("{}.", p.file_stem()?.to_string_lossy().to_lowercase());
    let name_of = |q: &Path| {
        q.file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default()
    };
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|ft| ft.is_file()))
        .map(|e| e.path())
        .filter(|q| {
            let n = name_of(q);
            n.starts_with(&prefix) && n.ends_with(".lrc")
        })
        .collect();
    found.sort_by_key(|q| {
        let n = name_of(q);
        (!n.contains(".en"), n.len())
    });
    found
        .into_iter()
        .find_map(|q| read_text(&q).map(|t| (q, t)))
}

fn find_lrc(path: &str) -> Option<String> {
    find_lrc_file(path).map(|(_, t)| t)
}

fn embedded_lyrics(path: &str) -> Option<String> {
    let tagged = read_tagged(path).ok()?;
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag())?;
    tag.get_string(&ItemKey::Lyrics)
        .map(|s| s.to_string())
        .filter(|s| !s.trim().is_empty())
}

fn embed_lyrics(path: &str, text: &str) -> Result<(), String> {
    let valid = validate_audio_path(path)?;
    let mut tagged = read_tagged(path)?;
    let existing_year = extract_year_universal(&tagged);
    if tagged.primary_tag().is_none() {
        let kind = tagged.primary_tag_type();
        tagged.insert_tag(Tag::new(kind));
    }
    let tag = tagged
        .primary_tag_mut()
        .ok_or("This file type can't hold lyrics")?;
    write_year_universal(tag, existing_year);
    tag.insert_text(ItemKey::Lyrics, text.to_string());
    safe_save_tagged(&mut tagged, &valid)
}

fn embed_with_retry(path: &str, text: &str) -> Result<(), String> {
    let mut last = String::new();
    for attempt in 0..3 {
        match embed_lyrics(path, text) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = e;
                if attempt < 2 {
                    thread::sleep(Duration::from_millis(500));
                }
            }
        }
    }
    Err(last)
}

fn store_lyrics(path: &str, text: &str, embed: bool) -> (bool, Option<String>) {
    let Ok(valid) = validate_audio_path(path) else {
        return (false, Some("Invalid audio file path".into()));
    };
    if text.len() as u64 > MAX_LRC_BYTES {
        return (false, Some("Lyrics text is too large".into()));
    }
    let mut why = None;
    if embed {
        match embed_with_retry(path, text) {
            Ok(()) => return (true, None),
            Err(e) => why = Some(e),
        }
    }
    let _ = atomic_write(&valid.with_extension("lrc"), text.as_bytes());
    (false, why)
}

fn strip_suffix_ascii_ci<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    if !suffix.is_ascii() || s.len() < suffix.len() {
        return None;
    }
    let cut = s.len() - suffix.len();
    if !s.is_char_boundary(cut) {
        return None;
    }
    if s[cut..].eq_ignore_ascii_case(suffix) {
        Some(&s[..cut])
    } else {
        None
    }
}

fn clean_title(s: &str) -> String {
    let base = s.split(['|', '｜']).next().unwrap_or(s);
    let mut out = String::new();
    let mut depth = 0u32;
    for c in base.chars() {
        match c {
            '(' | '[' | '（' | '【' | '［' => depth += 1,
            ')' | ']' | '）' | '】' | '］' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let mut t = out.split_whitespace().collect::<Vec<_>>().join(" ");
    const NOISE: [&str; 11] = [
        "official music video",
        "official video",
        "official audio",
        "official mv",
        "lyric video",
        "lyrics",
        "audio",
        "video",
        "mv",
        "hd",
        "hq",
    ];
    while let Some(head) = NOISE.iter().find_map(|w| strip_suffix_ascii_ci(&t, w)) {
        t = head
            .trim_end_matches(|c: char| c == '-' || c == '\u{2013}' || c.is_whitespace())
            .to_string();
    }
    if t.is_empty() {
        base.trim().to_string()
    } else {
        t
    }
}

fn clean_artist(a: &str) -> String {
    let a = a.trim().trim_end_matches(" - Topic").trim();
    let a = strip_suffix_ascii_ci(a, "vevo").unwrap_or(a).trim();
    if a.eq_ignore_ascii_case("unknown artist") {
        String::new()
    } else {
        a.to_string()
    }
}

fn http_client() -> Option<&'static reqwest::blocking::Client> {
    static CLIENT: OnceLock<Option<reqwest::blocking::Client>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::blocking::Client::builder()
                .timeout(Duration::from_secs(15))
                .https_only(true)
                .redirect(reqwest::redirect::Policy::limited(3))
                .user_agent("GlassPlayer/0.1 (local music player)")
                .build()
                .ok()
        })
        .as_ref()
}

fn http_get_json(url: &str, params: &[(&str, String)]) -> Option<serde_json::Value> {
    let client = http_client()?;
    let parsed = Url::parse_with_params(url, params).ok()?;
    let resp = client.get(parsed).send().ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let mut buf = Vec::new();
    resp.take(MAX_HTTP_BYTES + 1).read_to_end(&mut buf).ok()?;
    if buf.len() as u64 > MAX_HTTP_BYTES {
        return None;
    }
    serde_json::from_slice(&buf).ok()
}

fn lyrics_field(v: &serde_json::Value, key: &str) -> Option<String> {
    v.get(key)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn has_timestamps(text: &str) -> bool {
    text.lines().any(|l| {
        let Some(rest) = l.trim_start().strip_prefix('[') else {
            return false;
        };
        let Some((mm, tail)) = rest.split_once(':') else {
            return false;
        };
        !mm.is_empty()
            && mm.chars().all(|c| c.is_ascii_digit())
            && tail.chars().next().is_some_and(|c| c.is_ascii_digit())
    })
}

fn choose_lyrics(file: Option<String>, emb: Option<String>) -> Option<(String, &'static str)> {
    match (file, emb) {
        (Some(f), Some(e)) if !has_timestamps(&f) && has_timestamps(&e) => Some((e, "embedded")),
        (Some(f), _) => Some((f, "file")),
        (None, Some(e)) => Some((e, "embedded")),
        (None, None) => None,
    }
}

struct Found {
    text: String,
    timed: bool,
    diff: Option<f64>,
}

fn their_length(item: &serde_json::Value) -> f64 {
    item.get("duration")
        .and_then(|d| d.as_f64())
        .unwrap_or(f64::MAX)
}

fn norm_match(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn match_penalty(item: &serde_json::Value, want_title: &str, want_artist: &str) -> f64 {
    let mut penalty = 0.0;
    let wt = norm_match(want_title);
    let got_title = item
        .get("trackName")
        .and_then(|v| v.as_str())
        .map(norm_match)
        .unwrap_or_default();
    if !wt.is_empty() && !got_title.is_empty() && got_title != wt {
        if got_title.contains(&wt) || wt.contains(&got_title) {
            penalty += 1.0;
        } else {
            penalty += 6.0;
        }
    }
    let wa = norm_match(want_artist);
    let got_artist = item
        .get("artistName")
        .and_then(|v| v.as_str())
        .map(norm_match)
        .unwrap_or_default();
    if !wa.is_empty() && !got_artist.is_empty() && got_artist != wa {
        if got_artist.contains(&wa) || wa.contains(&got_artist) {
            penalty += 1.0;
        } else {
            penalty += 5.0;
        }
    }
    penalty
}

fn timed_in(
    v: &serde_json::Value,
    duration: f64,
    tol: f64,
    want_title: &str,
    want_artist: &str,
) -> Option<(f64, f64, String)> {
    let mut best: Option<(f64, f64, String)> = None;
    for item in v.as_array()? {
        let Some(text) = lyrics_field(item, "syncedLyrics") else {
            continue;
        };
        let diff = (their_length(item) - duration).abs();
        if diff > tol {
            continue;
        }
        let score = diff + match_penalty(item, want_title, want_artist);
        if best.as_ref().is_none_or(|(s, _, _)| score < *s) {
            best = Some((score, diff, text));
        }
    }
    best
}

fn plain_in(
    v: &serde_json::Value,
    duration: f64,
    want_title: &str,
    want_artist: &str,
) -> Option<(f64, String)> {
    let mut best: Option<(f64, String)> = None;
    for item in v.as_array()? {
        let diff = (their_length(item) - duration).abs();
        if diff > 8.0 {
            continue;
        }
        let Some(text) = lyrics_field(item, "plainLyrics") else {
            continue;
        };
        let score = diff + match_penalty(item, want_title, want_artist);
        if best.as_ref().is_none_or(|(s, _)| score < *s) {
            best = Some((score, text));
        }
    }
    best
}

fn lrclib_lookup(raw_title: &str, raw_artist: &str, album: &str, duration: f64) -> Option<Found> {
    let trimmed_title = raw_title.trim();
    let cleaned_title = clean_title(trimmed_title);
    let artist = clean_artist(raw_artist);
    let dur = (duration.round() as i64).to_string();
    let has_album = !album.is_empty() && !album.eq_ignore_ascii_case("unknown album");

    // Prioritize exact metadata title first, then cleaned title (without brackets/MV noise).
    let mut title_variants: Vec<String> = Vec::new();
    if !cleaned_title.is_empty() {
        title_variants.push(cleaned_title.clone());
    }
    if !trimmed_title.is_empty() && !trimmed_title.eq_ignore_ascii_case(&cleaned_title) {
        title_variants.push(trimmed_title.to_string());
    }
    if title_variants.is_empty() {
        return None;
    }

    let mut guesses: Vec<(String, String)> = Vec::new();
    if !artist.is_empty() {
        for t in &title_variants {
            guesses.push((artist.clone(), t.clone()));
        }
    }
    if let Some((l, r)) = cleaned_title.split_once(" - ") {
        let pair = (l.trim().to_string(), r.trim().to_string());
        if !pair.0.is_empty() && !pair.1.is_empty() && !guesses.contains(&pair) {
            guesses.push(pair);
        }
    }

    let mut plain: Option<String> = None;

    // 1) Exact /api/get lookup: try with album_name first, then without album_name
    //    (compilation/soundtrack album tags often differ from LRCLIB's canonical album).
    for (i, (a, t)) in guesses.iter().enumerate() {
        let mut attempts: Vec<Vec<(&str, String)>> = Vec::new();
        if i == 0 && has_album {
            attempts.push(vec![
                ("track_name", t.clone()),
                ("artist_name", a.clone()),
                ("album_name", album.trim().to_string()),
                ("duration", dur.clone()),
            ]);
        }
        attempts.push(vec![
            ("track_name", t.clone()),
            ("artist_name", a.clone()),
            ("duration", dur.clone()),
        ]);

        for p in attempts {
            if let Some(v) = http_get_json("https://lrclib.net/api/get", &p) {
                if let Some(text) = lyrics_field(&v, "syncedLyrics") {
                    let diff = Some((their_length(&v) - duration).abs());
                    return Some(Found {
                        text,
                        timed: true,
                        diff,
                    });
                }
                if plain.is_none() {
                    plain = lyrics_field(&v, "plainLyrics");
                }
            }
        }
    }

    // 2) Structured /api/search using metadata track_name + artist_name, then broad query fallback.
    let mut searches: Vec<Vec<(&str, String)>> = guesses
        .iter()
        .map(|(a, t)| vec![("track_name", t.clone()), ("artist_name", a.clone())])
        .collect();
    if !artist.is_empty() {
        searches.push(vec![("q", format!("{artist} {cleaned_title}"))]);
    }
    searches.push(vec![("q", cleaned_title.clone())]);

    let results: Vec<serde_json::Value> = searches
        .iter()
        .filter_map(|p| http_get_json("https://lrclib.net/api/search", p))
        .collect();

    for tol in [3.0, 8.0] {
        let best = results
            .iter()
            .filter_map(|v| timed_in(v, duration, tol, &cleaned_title, &artist))
            .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        if let Some((_, diff, text)) = best {
            return Some(Found {
                text,
                timed: true,
                diff: Some(diff),
            });
        }
    }

    if plain.is_none() {
        plain = results
            .iter()
            .filter_map(|v| plain_in(v, duration, &cleaned_title, &artist))
            .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(_, text)| text);
    }
    plain.map(|text| Found {
        text,
        timed: false,
        diff: None,
    })
}

enum LyricsOutcome {
    Embedded { timed: bool },
    AlreadyHad,
    Sidecar(String),
    NotFound,
}

fn ensure_lyrics(m: &Meta, embed: bool) -> LyricsOutcome {
    if find_lrc(&m.path).is_some() || embedded_lyrics(&m.path).is_some() {
        return LyricsOutcome::AlreadyHad;
    }
    let Some(found) = lrclib_lookup(&m.title, &m.artist, &m.album, m.duration) else {
        return LyricsOutcome::NotFound;
    };
    match store_lyrics(&m.path, &found.text, embed) {
        (true, _) => LyricsOutcome::Embedded { timed: found.timed },
        (false, why) => LyricsOutcome::Sidecar(why.unwrap_or_default()),
    }
}

fn lyrics_summary(metas: &[Meta]) -> String {
    let (mut timed, mut plain, mut had, mut sidecar, mut missing) = (0, 0, 0, 0, 0);
    let mut first_err = String::new();
    for m in metas {
        match ensure_lyrics(m, true) {
            LyricsOutcome::Embedded { timed: true } => timed += 1,
            LyricsOutcome::Embedded { timed: false } => plain += 1,
            LyricsOutcome::AlreadyHad => had += 1,
            LyricsOutcome::Sidecar(e) => {
                sidecar += 1;
                if first_err.is_empty() {
                    first_err = e;
                }
            }
            LyricsOutcome::NotFound => missing += 1,
        }
    }
    let mut parts = Vec::new();
    if timed > 0 {
        parts.push(format!("{timed} with timed lyrics embedded"));
    }
    if plain > 0 {
        parts.push(format!(
            "{plain} embedded without timing (no timed version found)"
        ));
    }
    if had > 0 {
        parts.push(format!("{had} already had lyrics"));
    }
    if sidecar > 0 {
        parts.push(format!(
            "{sidecar} saved as .lrc (couldn't embed: {first_err})"
        ));
    }
    if missing > 0 {
        parts.push(format!("{missing} without matching lyrics"));
    }
    parts.join(", ")
}

fn remove_embedded_lyrics(path: &str) -> Result<(), String> {
    let valid = validate_audio_path(path)?;
    let mut tagged = read_tagged(path)?;
    let existing_year = extract_year_universal(&tagged);
    let kinds: Vec<TagType> = tagged.tags().iter().map(|t| t.tag_type()).collect();
    for kind in kinds {
        if let Some(tag) = tagged.tag_mut(kind) {
            write_year_universal(tag, existing_year);
            tag.remove_key(&ItemKey::Lyrics);
        }
    }
    safe_save_tagged(&mut tagged, &valid)
}

fn shift_tag(inner: &str, delta: f64) -> Option<String> {
    let (mm, sec) = inner.split_once(':')?;
    if mm.is_empty() || !mm.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let sec = sec.replace(':', ".");
    if !sec.chars().next()?.is_ascii_digit() || !sec.chars().all(|c| c.is_ascii_digit() || c == '.')
    {
        return None;
    }
    let total = mm.parse::<f64>().ok()? * 60.0 + sec.parse::<f64>().ok()? + delta;
    if !total.is_finite() {
        return None;
    }
    let cs = (total.max(0.0) * 100.0).round() as u64;
    Some(format!(
        "[{:02}:{:02}.{:02}]",
        cs / 6000,
        (cs % 6000) / 100,
        cs % 100
    ))
}

fn shift_lrc(text: &str, delta: f64) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some(start) = rest.find('[') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find(']') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let inner = &after[..end];
        match shift_tag(inner, delta) {
            Some(tag) => out.push_str(&tag),
            None => {
                out.push('[');
                out.push_str(inner);
                out.push(']');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

#[derive(Serialize)]
struct LyricsInfo {
    text: String,
    source: &'static str,
}

#[tauri::command]
fn get_lyrics(path: String) -> Option<LyricsInfo> {
    choose_lyrics(find_lrc(&path), embedded_lyrics(&path))
        .map(|(text, source)| LyricsInfo { text, source })
}

#[derive(Serialize)]
struct FetchedLyrics {
    text: String,
    embedded: bool,
    embed_error: Option<String>,
    timed: bool,
    length_diff: Option<f64>,
}

#[tauri::command]
async fn fetch_lyrics(
    path: String,
    embed_in_file: bool,
    timed_only: bool,
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
) -> Result<FetchedLyrics, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<FetchedLyrics, String> {
        let m = meta_for(&path)?;
        let use_title = title
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or(m.title);
        let use_artist = artist
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or(m.artist);
        let use_album = album
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or(m.album);
        let found = lrclib_lookup(&use_title, &use_artist, &use_album, m.duration)
            .ok_or("No lyrics found online for this song.")?;
        if timed_only && !found.timed {
            return Err("No timed lyrics found yet. Your current lyrics were kept.".into());
        }
        let (embedded, embed_error) = store_lyrics(&path, &found.text, embed_in_file);
        Ok(FetchedLyrics {
            text: found.text,
            embedded,
            embed_error,
            timed: found.timed,
            length_diff: found.diff,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn export_lyrics(path: String, dest_path: String) -> Result<(), String> {
    if dest_path.is_empty()
        || dest_path.contains('\0')
        || dest_path.starts_with(r"\\.\")
        || dest_path.starts_with(r"\\?\GLOBALROOT")
    {
        return Err("Invalid destination path.".into());
    }
    let dest = PathBuf::from(&dest_path);
    let ext_ok = dest
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_lowercase().as_str(), "lrc" | "txt"));
    if !ext_ok {
        return Err("Exported lyrics must be saved as a .lrc or .txt file.".into());
    }
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        validate_audio_path(&path)?;
        let (text, _) = choose_lyrics(find_lrc(&path), embedded_lyrics(&path))
            .ok_or("This song has no lyrics to export.")?;
        atomic_write(&dest, text.as_bytes())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn embed_sidecar(path: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        let (lrc, text) = find_lrc_file(&path).ok_or("No .lrc file next to this song.")?;
        embed_lyrics(&path, &text)?;
        if embedded_lyrics(&path).is_none() {
            return Err("Couldn't verify the embedded lyrics, so the .lrc was kept.".into());
        }
        let _ = std::fs::remove_file(lrc);
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn remove_lyrics(path: String, source: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
        validate_audio_path(&path)?;
        match source.as_str() {
            "embedded" => {
                let text = embedded_lyrics(&path).ok_or("This song has no embedded lyrics.")?;
                remove_embedded_lyrics(&path)?;
                Ok(text)
            }
            "file" => {
                let (file, text) = find_lrc_file(&path).ok_or("No .lrc file next to this song.")?;
                std::fs::remove_file(file).map_err(|e| e.to_string())?;
                Ok(text)
            }
            _ => Err("Unknown lyrics source.".into()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn restore_lyrics(path: String, text: String, embed_in_file: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        validate_audio_path(&path)?;
        match store_lyrics(&path, &text, embed_in_file) {
            (false, Some(why)) => Err(format!(
                "Couldn't embed ({why}); saved as a .lrc file instead."
            )),
            _ => Ok(()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn save_lyrics_delay(path: String, source: String, delay: f64) -> Result<String, String> {
    if !delay.is_finite() {
        return Err("Invalid timing shift.".into());
    }
    tauri::async_runtime::spawn_blocking(move || -> Result<String, String> {
        validate_audio_path(&path)?;
        let (file, text) = match source.as_str() {
            "embedded" => (
                None,
                embedded_lyrics(&path).ok_or("This song has no embedded lyrics.")?,
            ),
            "file" => {
                let (f, t) = find_lrc_file(&path).ok_or("No .lrc file next to this song.")?;
                (Some(f), t)
            }
            _ => return Err("Unknown lyrics source.".into()),
        };
        if !has_timestamps(&text) {
            return Err("These lyrics have no timestamps to shift.".into());
        }
        let shifted = shift_lrc(&text, delay);
        match file {
            Some(f) => atomic_write(&f, shifted.as_bytes())?,
            None => embed_with_retry(&path, &shifted)?,
        }
        Ok(shifted)
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------- Persistence: Library, Watched Folders, Collections, Session ----------
#[tauri::command]
async fn load_library(app: tauri::AppHandle) -> Result<Vec<Meta>, String> {
    let file = data_file(&app, "library.json")?;
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let paths: Vec<String> = read_json::<Vec<String>>(&file)
            .into_iter()
            .take(MAX_SCAN_FILES)
            .collect();
        scan_paths_parallel(Some(&app_clone), &paths)
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_library(app: tauri::AppHandle, paths: Vec<String>) -> Result<(), String> {
    let file = data_file(&app, "library.json")?;
    tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        let filtered: Vec<String> = paths
            .into_iter()
            .take(MAX_SCAN_FILES)
            .filter(|p| !p.is_empty() && !p.contains('\0') && has_audio_ext(Path::new(p)))
            .collect();
        write_json(&file, &filtered)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn load_collections(app: tauri::AppHandle) -> Result<Collections, String> {
    let file = data_file(&app, "collections.json")?;
    tauri::async_runtime::spawn_blocking(move || read_json::<Collections>(&file))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_collections(app: tauri::AppHandle, collections: Collections) -> Result<(), String> {
    let file = data_file(&app, "collections.json")?;
    tauri::async_runtime::spawn_blocking(move || write_json(&file, &collections))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn load_session(app: tauri::AppHandle) -> Result<Session, String> {
    let file = data_file(&app, "session.json")?;
    tauri::async_runtime::spawn_blocking(move || read_json::<Session>(&file))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_session(app: tauri::AppHandle, session: Session) -> Result<(), String> {
    let file = data_file(&app, "session.json")?;
    tauri::async_runtime::spawn_blocking(move || write_json(&file, &session))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn load_folders(app: tauri::AppHandle) -> Result<Vec<String>, String> {
    let file = data_file(&app, "folders.json")?;
    tauri::async_runtime::spawn_blocking(move || read_json::<Vec<String>>(&file))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn save_folders(app: tauri::AppHandle, folders: Vec<String>) -> Result<(), String> {
    let file = data_file(&app, "folders.json")?;
    tauri::async_runtime::spawn_blocking(move || {
        let mut seen = HashSet::new();
        let clean: Vec<String> = folders
            .into_iter()
            .filter(|f| validate_dir_path(f).is_ok() && seen.insert(f.to_lowercase()))
            .collect();
        write_json(&file, &clean)
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------- Folder import & Watched-folder rescan ----------
fn collect_audio(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > MAX_SCAN_DEPTH || out.len() >= MAX_SCAN_FILES {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        if out.len() >= MAX_SCAN_FILES {
            break;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        let p = entry.path();
        if ft.is_dir() {
            collect_audio(&p, out, depth + 1);
        } else if ft.is_file() && has_audio_ext(&p) {
            out.push(p);
        }
    }
}

fn norm_folder_key(p: &str) -> String {
    p.trim().trim_end_matches(['\\', '/']).to_lowercase()
}

fn is_subpath_of(child_key: &str, parent_key: &str) -> bool {
    if child_key == parent_key {
        return true;
    }
    child_key
        .strip_prefix(parent_key)
        .is_some_and(|rest| rest.starts_with('\\') || rest.starts_with('/'))
}

#[tauri::command]
async fn add_folder(app: tauri::AppHandle, path: String) -> Result<Vec<Meta>, String> {
    let dir = validate_dir_path(&path)?;
    let folders_file = data_file(&app, "folders.json")?;
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // Remember this folder for future Rescans without duplicating nested parent/child dirs
        let mut folders = read_json::<Vec<String>>(&folders_file);
        let new_key = norm_folder_key(&path);
        let covered_by_existing = folders
            .iter()
            .any(|f| is_subpath_of(&new_key, &norm_folder_key(f)));
        if !covered_by_existing {
            folders.retain(|f| !is_subpath_of(&norm_folder_key(f), &new_key));
            folders.push(path);
            let _ = write_json(&folders_file, &folders);
        }

        let mut files = Vec::new();
        collect_audio(&dir, &mut files, 0);
        files.sort_by_key(|p| p.to_string_lossy().to_lowercase());
        let strs: Vec<String> = files
            .into_iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        scan_paths_parallel(Some(&app_clone), &strs)
    })
    .await
    .map_err(|e| e.to_string())
}

#[derive(Serialize)]
struct RescanResult {
    songs: Vec<Meta>,
    folders: Vec<String>,
}

#[tauri::command]
async fn rescan_folders(app: tauri::AppHandle) -> Result<RescanResult, String> {
    let folders_file = data_file(&app, "folders.json")?;
    let app_clone = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let saved = read_json::<Vec<String>>(&folders_file);
        let valid_folders: Vec<String> = saved
            .into_iter()
            .filter(|f| validate_dir_path(f).is_ok())
            .collect();
        let _ = write_json(&folders_file, &valid_folders);

        let mut files = Vec::new();
        for f in &valid_folders {
            collect_audio(Path::new(f), &mut files, 0);
        }
        files.sort_by_key(|p| p.to_string_lossy().to_lowercase());
        let mut seen = HashSet::new();
        let strs: Vec<String> = files
            .into_iter()
            .map(|p| p.to_string_lossy().to_string())
            .filter(|s| seen.insert(s.to_lowercase()))
            .collect();
        let songs = scan_paths_parallel(Some(&app_clone), &strs);
        RescanResult {
            songs,
            folders: valid_folders,
        }
    })
    .await
    .map_err(|e| e.to_string())
}

// ---------- yt-dlp downloader with live progress, format choice & cancellation ----------
#[derive(Serialize)]
struct Downloaded {
    songs: Vec<Meta>,
    lyrics_note: Option<String>,
}

#[derive(Serialize, Clone)]
struct DownloadProgress {
    percent: Option<f32>,
    stage: String,
}

fn is_disallowed_host(host: &str) -> bool {
    let lower = host.trim_end_matches('.').to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".localhost") || lower.ends_with(".local") {
        return true;
    }
    if let Ok(ip) = lower
        .trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<IpAddr>()
    {
        return match ip {
            IpAddr::V4(v4) => {
                v4.is_loopback()
                    || v4.is_private()
                    || v4.is_link_local()
                    || v4.is_broadcast()
                    || v4.is_unspecified()
                    || v4.is_multicast()
            }
            IpAddr::V6(v6) => {
                v6.is_loopback()
                    || v6.is_unspecified()
                    || v6.is_multicast()
                    || (v6.segments()[0] & 0xfe00) == 0xfc00
                    || (v6.segments()[0] & 0xffc0) == 0xfe80
            }
        };
    }
    false
}

fn validate_download_target(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Please enter a link or search query.".into());
    }
    if trimmed.len() > 2048 || trimmed.chars().any(|c| c.is_control()) {
        return Err("Invalid link or query.".into());
    }
    if trimmed.contains("://") {
        let parsed = Url::parse(trimmed).map_err(|_| "Invalid URL.".to_string())?;
        if parsed.scheme() != "https" && parsed.scheme() != "http" {
            return Err("Only http:// and https:// links are allowed.".into());
        }
        let host = parsed.host_str().ok_or("URL is missing a host.")?;
        if is_disallowed_host(host) {
            return Err("Local and private network URLs are not allowed.".into());
        }
        Ok(parsed.to_string())
    } else {
        Ok(format!("ytsearch1:{trimmed}"))
    }
}

fn find_in_path(exe: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    let candidates: Vec<String> = if cfg!(target_os = "windows") {
        vec![format!("{exe}.exe"), format!("{exe}.cmd"), exe.to_string()]
    } else {
        vec![exe.to_string()]
    };
    for dir in std::env::split_paths(&path_var) {
        if dir.as_os_str().is_empty() || dir == Path::new(".") {
            continue;
        }
        for name in &candidates {
            let full = dir.join(name);
            if full.is_file() {
                return Some(full);
            }
        }
    }
    None
}

fn unique_dest_path(dir: &Path, file_name: &std::ffi::OsStr) -> PathBuf {
    let candidate = dir.join(file_name);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(file_name);
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "song".into());
    let ext = path.extension().and_then(|e| e.to_str());
    for i in 2..10_000 {
        let name = match ext {
            Some(e) => format!("{stem} ({i}).{e}"),
            None => format!("{stem} ({i})"),
        };
        let next = dir.join(name);
        if !next.exists() {
            return next;
        }
    }
    dir.join(format!(
        "{stem}_{}_{}.opus",
        std::process::id(),
        TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ))
}

fn parse_ytdlp_progress(line: &str) -> Option<DownloadProgress> {
    let trimmed = line.trim();
    if let Some(rest) = trimmed.strip_prefix("[download]") {
        if let Some(pct_idx) = rest.find('%') {
            let before = rest[..pct_idx].trim();
            let num_str = before.split_whitespace().last().unwrap_or("");
            if let Ok(p) = num_str.parse::<f32>()
                && p.is_finite()
            {
                let clamped = p.clamp(0.0, 100.0);
                return Some(DownloadProgress {
                    percent: Some(clamped),
                    stage: format!("Downloading… {}%", clamped.round() as u32),
                });
            }
        }
        if rest.contains("Destination:") {
            return Some(DownloadProgress {
                percent: Some(0.0),
                stage: "Starting download…".into(),
            });
        }
    } else if trimmed.starts_with("[ExtractAudio]") {
        return Some(DownloadProgress {
            percent: None,
            stage: "Converting audio…".into(),
        });
    } else if trimmed.starts_with("[Metadata]") || trimmed.starts_with("[EmbedThumbnail]") {
        return Some(DownloadProgress {
            percent: None,
            stage: "Embedding cover & metadata…".into(),
        });
    }
    None
}

fn kill_process_tree(pid: u32) {
    #[cfg(target_os = "windows")]
    {
        let mut cmd = Command::new("taskkill");
        cmd.args(["/PID", &pid.to_string(), "/T", "/F"]);
        cmd.creation_flags(0x08000000);
        let _ = cmd.output();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .output();
    }
}

#[tauri::command]
fn cancel_download(dl: State<DownloadState>) {
    dl.cancelled.store(true, Ordering::SeqCst);
    if let Some(pid) = *lock_or_recover(&dl.active_pid) {
        kill_process_tree(pid);
    }
}

#[tauri::command]
async fn download_url(
    app: tauri::AppHandle,
    url_or_query: String,
    embed_in_file: bool,
    format: Option<String>,
) -> Result<Downloaded, String> {
    let target = validate_download_target(&url_or_query)?;
    let ytdlp = find_in_path("yt-dlp")
        .ok_or("Failed to find yt-dlp in PATH. Please install yt-dlp and ffmpeg.")?;

    let audio_fmt = match format.as_deref() {
        Some("opus") => "opus",
        _ => "mp3",
    };

    let base_dir = app
        .path()
        .audio_dir()
        .or_else(|_| app.path().download_dir())
        .map_err(|e| e.to_string())?
        .join("GlassPlayer");

    let batch_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp_dir = base_dir.join(format!(".tmp_{batch_id}_{seq}"));
    std::fs::create_dir_all(&temp_dir).map_err(|e| e.to_string())?;

    let out_template = temp_dir
        .join("%(title)s.%(ext)s")
        .to_string_lossy()
        .to_string();

    let temp_dir_clone = temp_dir.clone();
    let base_dir_clone = base_dir.clone();
    let app_clone = app.clone();

    tauri::async_runtime::spawn_blocking(move || {
        let dl = app_clone.state::<DownloadState>();
        dl.cancelled.store(false, Ordering::SeqCst);
        let _ = app_clone.emit(
            "download-progress",
            DownloadProgress {
                percent: None,
                stage: "Looking up video…".into(),
            },
        );

        let mut cmd = Command::new(&ytdlp);
        let mut args = vec![
            "--ignore-config",
            "--no-exec",
            "--newline",
            "--progress",
            "-x",
            "--audio-format",
            audio_fmt,
            "--audio-quality",
            "0",
            "--embed-metadata",
            "--embed-thumbnail",
            "--convert-thumbnails",
            "jpg",
            "--no-playlist",
            "-o",
            &out_template,
            "--",
            &target,
        ];
        // Note: opus thumbnail conversion to jpg is universally supported by lofty & Windows.
        cmd.args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let _ = &mut args;

        #[cfg(target_os = "windows")]
        cmd.creation_flags(0x08000000);

        let mut child = cmd.spawn().map_err(|e| {
            let _ = std::fs::remove_dir_all(&temp_dir_clone);
            format!("Failed to run yt-dlp (is it installed in PATH?): {}", e)
        })?;

        *lock_or_recover(&dl.active_pid) = Some(child.id());

        // Drain stderr on a helper thread so pipes never deadlock.
        let stderr_handle = child.stderr.take().map(|err| {
            thread::spawn(move || {
                let mut s = String::new();
                let mut r = BufReader::new(err);
                let _ = r.read_to_string(&mut s);
                s
            })
        });

        if let Some(stdout) = child.stdout.take() {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                if let Some(prog) = parse_ytdlp_progress(&line) {
                    let _ = app_clone.emit("download-progress", prog);
                }
            }
        }

        let status = child.wait().map_err(|e| {
            *lock_or_recover(&dl.active_pid) = None;
            let _ = std::fs::remove_dir_all(&temp_dir_clone);
            e.to_string()
        })?;
        *lock_or_recover(&dl.active_pid) = None;

        let stderr_text = stderr_handle
            .and_then(|h| h.join().ok())
            .unwrap_or_default();

        if dl.cancelled.swap(false, Ordering::SeqCst) {
            let _ = std::fs::remove_dir_all(&temp_dir_clone);
            return Err("Download cancelled.".into());
        }

        if !status.success() {
            let _ = std::fs::remove_dir_all(&temp_dir_clone);
            return Err(format!(
                "yt-dlp error: {}",
                stderr_text.lines().last().unwrap_or("Download failed")
            ));
        }

        let mut final_audio_paths = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&temp_dir_clone) {
            for entry in entries.flatten() {
                if !entry.file_type().is_ok_and(|ft| ft.is_file()) {
                    continue;
                }
                let path = entry.path();
                if !has_audio_ext(&path) {
                    continue;
                }
                if let Some(name) = path.file_name() {
                    let dest = unique_dest_path(&base_dir_clone, name);
                    if std::fs::rename(&path, &dest).is_ok() {
                        final_audio_paths.push(dest);
                    }
                }
            }
        }
        let _ = std::fs::remove_dir_all(&temp_dir_clone);

        let metas = final_audio_paths
            .iter()
            .filter_map(|p| meta_for(&p.to_string_lossy()).ok())
            .collect::<Vec<Meta>>();

        if metas.is_empty() {
            return Err("No audio file was produced.".into());
        }
        let lyrics_note = if embed_in_file {
            let _ = app_clone.emit(
                "download-progress",
                DownloadProgress {
                    percent: None,
                    stage: "Fetching lyrics…".into(),
                },
            );
            Some(lyrics_summary(&metas))
        } else {
            None
        };
        Ok(Downloaded {
            songs: metas,
            lyrics_note,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

fn cleanup_stale_dir_entries(dir: &Path, prefix: &str, dirs_only: bool) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.starts_with(prefix) {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if dirs_only && ft.is_dir() {
            let _ = std::fs::remove_dir_all(entry.path());
        } else if !dirs_only && ft.is_file() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn set_window_visibility(app: &tauri::AppHandle, visible: bool) {
    let tray = app.state::<TrayState>();
    if tray.window_visible.swap(visible, Ordering::Relaxed) != visible {
        let _ = app.emit("window-visibility", visible);
    }
}

fn show_main_window(app: &tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        set_window_visibility(app, true);
    }
}

fn extract_cli_audio_args(args: impl IntoIterator<Item = String>) -> Vec<String> {
    args.into_iter()
        .skip(1)
        .filter(|a| !a.starts_with('-'))
        .filter(|a| validate_audio_path(a).is_ok() || validate_dir_path(a).is_ok())
        .collect()
}

// ---------- App ----------
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let shared = Arc::new(Shared::default());
    let (tx, rx) = mpsc::channel::<Cmd>();
    let initial_files = extract_cli_audio_args(std::env::args());

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            show_main_window(app);
            let files = extract_cli_audio_args(args);
            if !files.is_empty() {
                let _ = app.emit("open-files", files);
            }
        }))
        .plugin(tauri_plugin_window_state::Builder::default().build())
        .plugin(tauri_plugin_dialog::init())
        .manage(Audio {
            tx: Mutex::new(tx),
            shared: shared.clone(),
        })
        .manage(TrayState {
            close_to_tray: AtomicBool::new(true),
            quitting: AtomicBool::new(false),
            window_visible: AtomicBool::new(true),
        })
        .manage(StartupFiles(Mutex::new(initial_files)))
        .manage(DownloadState::default())
        .on_window_event(|window, event| match event {
            WindowEvent::CloseRequested { api, .. } => {
                let tray = window.state::<TrayState>();
                if !tray.quitting.load(Ordering::Relaxed)
                    && tray.close_to_tray.load(Ordering::Relaxed)
                {
                    api.prevent_close();
                    set_window_visibility(window.app_handle(), false);
                    let _ = window.hide();
                }
            }
            WindowEvent::Resized(size) => {
                let visible = size.width > 0
                    && size.height > 0
                    && !window.is_minimized().unwrap_or(false)
                    && window.is_visible().unwrap_or(true);
                set_window_visibility(window.app_handle(), visible);
            }
            WindowEvent::Focused(focused) => {
                let visible = *focused
                    || (!window.is_minimized().unwrap_or(false)
                        && window.is_visible().unwrap_or(true));
                set_window_visibility(window.app_handle(), visible);
            }
            _ => {}
        })
        .setup(move |app| {
            engine::spawn(shared, rx);

            if let Ok(base_dir) = app
                .path()
                .audio_dir()
                .or_else(|_| app.path().download_dir())
            {
                cleanup_stale_dir_entries(&base_dir.join("GlassPlayer"), ".tmp_", true);
            }

            let cache_root = app
                .path()
                .app_cache_dir()
                .unwrap_or_else(|_| std::env::temp_dir());
            let cover_dir = cache_root.join("covers");
            let thumb_dir = cache_root.join("thumbs");
            cleanup_stale_dir_entries(&cover_dir, "glassplayer_cover_", false);
            app.manage(ThumbDir(thumb_dir));

            // System tray icon & playback menu
            if let Ok(show_i) = MenuItem::with_id(app, "show", "Show GlassPlayer", true, None::<&str>)
                && let Ok(toggle_i) =
                    MenuItem::with_id(app, "toggle", "Play / Pause", true, None::<&str>)
                && let Ok(next_i) = MenuItem::with_id(app, "next", "Next Track", true, None::<&str>)
                && let Ok(prev_i) =
                    MenuItem::with_id(app, "prev", "Previous Track", true, None::<&str>)
                && let Ok(quit_i) = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)
                && let Ok(menu) =
                    Menu::with_items(app, &[&show_i, &toggle_i, &next_i, &prev_i, &quit_i])
            {
                let mut builder = TrayIconBuilder::new()
                    .menu(&menu)
                    .tooltip("GlassPlayer")
                    .show_menu_on_left_click(false)
                    .on_menu_event(|app, event| match event.id.as_ref() {
                        "show" => show_main_window(app),
                        "toggle" => {
                            let _ = app.emit("tray-action", "toggle");
                        }
                        "next" => {
                            let _ = app.emit("tray-action", "next");
                        }
                        "prev" => {
                            let _ = app.emit("tray-action", "prev");
                        }
                        "quit" => {
                            app.state::<TrayState>()
                                .quitting
                                .store(true, Ordering::SeqCst);
                            app.exit(0);
                        }
                        _ => {}
                    })
                    .on_tray_icon_event(|tray, event| {
                        if let TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        } = event
                        {
                            show_main_window(tray.app_handle());
                        }
                    });
                if let Some(icon) = app.default_window_icon() {
                    builder = builder.icon(icon.clone());
                }
                let _ = builder.build(app);
            }

            #[cfg(target_os = "windows")]
            let hwnd = app.get_webview_window("main").and_then(|win| {
                let _ = window_vibrancy::apply_mica(&win, Some(true));
                win.hwnd().ok().map(|h| h.0)
            });
            #[cfg(not(target_os = "windows"))]
            let hwnd: Option<*mut std::ffi::c_void> = None;

            app.manage(Smtc::new(hwnd, app.handle().clone(), cover_dir));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            play,
            set_next,
            set_close_to_tray,
            take_startup_files,
            update_smtc_meta,
            update_smtc_modes,
            pause,
            resume,
            stop,
            set_volume,
            seek,
            get_state,
            read_meta,
            read_metas,
            get_cover,
            get_thumb,
            get_lyrics,
            add_folder,
            rescan_folders,
            load_folders,
            save_folders,
            load_library,
            save_library,
            load_collections,
            save_collections,
            load_session,
            save_session,
            download_url,
            cancel_download,
            fetch_lyrics,
            export_lyrics,
            embed_sidecar,
            remove_lyrics,
            restore_lyrics,
            save_lyrics_delay,
            write_meta
        ])
        .build(tauri::generate_context!())
        .expect("error while building app");

    app.run(|app_handle, event| {
        if matches!(event, RunEvent::Exit) {
            if let Some(smtc) = app_handle.try_state::<Smtc>() {
                smtc.clear_cover();
            }
            if let Some(dl) = app_handle.try_state::<DownloadState>()
                && let Some(pid) = *lock_or_recover(&dl.active_pid)
            {
                kill_process_tree(pid);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_year_extracts_valid_four_digit_years() {
        assert_eq!(parse_year_any("2026"), Some(2026));
        assert_eq!(parse_year_any("2025//2025"), Some(2025));
        assert_eq!(parse_year_any("2024-05-10"), Some(2024));
        assert_eq!(parse_year_any("99"), None);
        assert_eq!(parse_year_any("0999"), None);
    }

    #[test]
    fn clean_title_and_artist_handle_unicode_and_noise() {
        assert_eq!(clean_title("Song Name (Official Video)"), "Song Name");
        assert_eq!(clean_title("Track - Official Audio"), "Track");
        assert_eq!(clean_title("İstanbul - HD"), "İstanbul");
        assert_eq!(clean_title("夜に駆ける【Official MV】"), "夜に駆ける");
        assert_eq!(clean_title("밤편지（Live）｜IU"), "밤편지");
        assert_eq!(clean_artist("ArtistVEVO"), "Artist");
        assert_eq!(clean_artist("İstanbulVEVO"), "İstanbul");
        assert_eq!(clean_artist("Band - Topic"), "Band");
        assert_eq!(clean_artist("Unknown artist"), "");
    }

    #[test]
    fn decode_text_bytes_handles_utf8_and_utf16_boms() {
        let sample = "[00:01.00]夜に駆ける / 밤편지";
        assert_eq!(decode_text_bytes(sample.as_bytes()), sample);

        let mut le = vec![0xFF, 0xFE];
        for u in sample.encode_utf16() {
            le.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(decode_text_bytes(&le), sample);

        let mut be = vec![0xFE, 0xFF];
        for u in sample.encode_utf16() {
            be.extend_from_slice(&u.to_be_bytes());
        }
        assert_eq!(decode_text_bytes(&be), sample);
    }

    #[test]
    fn shift_lrc_shifts_timestamps_and_clamps_at_zero() {
        let input = "[ti:Test]\n[00:01.00]First\n[01:02.50]Second";
        assert_eq!(
            shift_lrc(input, -2.0),
            "[ti:Test]\n[00:00.00]First\n[01:00.50]Second"
        );
        assert_eq!(
            shift_lrc(input, 1.5),
            "[ti:Test]\n[00:02.50]First\n[01:04.00]Second"
        );
    }

    #[test]
    fn validate_download_target_blocks_ssrf_and_bad_schemes() {
        assert!(validate_download_target("https://www.youtube.com/watch?v=abc").is_ok());
        assert_eq!(
            validate_download_target("daft punk around the world").unwrap(),
            "ytsearch1:daft punk around the world"
        );
        assert!(validate_download_target("file:///C:/Windows/win.ini").is_err());
        assert!(validate_download_target("http://127.0.0.1:8080/secret").is_err());
        assert!(validate_download_target("http://localhost/admin").is_err());
        assert!(validate_download_target("http://192.168.1.1/").is_err());
        assert!(validate_download_target("http://169.254.169.254/latest/meta-data/").is_err());
        assert!(validate_download_target("line1\nline2").is_err());
    }

    #[test]
    fn truncate_utf8_bytes_respects_cjk_char_boundaries() {
        let title = format!("{}ウa", "x".repeat(29));
        assert_eq!(title.len(), 33);
        let cut = truncate_utf8_bytes(&title, 30);
        assert_eq!(cut.len(), 29);
        assert_eq!(cut, "x".repeat(29));

        let jpn = "夜に駆けるアニメーションソングタイトル";
        let cut_jpn = truncate_utf8_bytes(jpn, 30);
        assert!(cut_jpn.len() <= 30);
        assert!(cut_jpn.is_char_boundary(cut_jpn.len()));
    }

    #[test]
    fn parse_ytdlp_progress_extracts_percentage_and_stages() {
        let p = parse_ytdlp_progress("[download]  48.6% of   4.23MiB at  1.20MiB/s ETA 00:02")
            .expect("should parse");
        assert!((p.percent.unwrap() - 48.6).abs() < 0.01);
        assert_eq!(p.stage, "Downloading… 49%");

        let e = parse_ytdlp_progress("[ExtractAudio] Destination: song.opus").expect("extract");
        assert!(e.percent.is_none());
        assert_eq!(e.stage, "Converting audio…");
    }

    #[test]
    fn safe_duration_handles_non_finite() {
        assert!(safe_duration(f64::NAN).is_none());
        assert!(safe_duration(f64::INFINITY).is_none());
        assert!(safe_duration(-1.0).is_none());
        assert_eq!(safe_duration(12.5), Some(Duration::from_secs_f64(12.5)));
    }

    #[test]
    fn lyrics_match_penalty_prefers_exact_metadata_title_and_artist() {
        let exact = serde_json::json!({
            "trackName": "夜に駆ける",
            "artistName": "YOASOBI",
        });
        let remix = serde_json::json!({
            "trackName": "夜に駆ける (Remix)",
            "artistName": "YOASOBI",
        });
        let wrong = serde_json::json!({
            "trackName": "Different Song",
            "artistName": "Other Artist",
        });
        assert_eq!(match_penalty(&exact, "夜に駆ける", "YOASOBI"), 0.0);
        assert!(
            match_penalty(&exact, "夜に駆ける", "YOASOBI")
                < match_penalty(&remix, "夜に駆ける", "YOASOBI")
        );
        assert!(
            match_penalty(&remix, "夜に駆ける", "YOASOBI")
                < match_penalty(&wrong, "夜に駆ける", "YOASOBI")
        );
    }

    #[test]
    fn find_broken_id3v23_apic_detects_utf16_single_null_jpeg() {
        let mut apic_body = vec![0x01]; // broken UTF-16 encoding
        apic_body.extend_from_slice(b"image/jpeg\0");
        apic_body.push(0x03); // CoverFront
        apic_body.push(0x00); // single-byte null (lofty 0.21 bug)
        apic_body.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10]);

        let frame_len = apic_body.len() as u32;
        let total_body = 10 + apic_body.len();
        let mut tag = Vec::new();
        tag.extend_from_slice(b"ID3\x03\x00\x00");
        tag.extend_from_slice(&[
            ((total_body >> 21) & 0x7F) as u8,
            ((total_body >> 14) & 0x7F) as u8,
            ((total_body >> 7) & 0x7F) as u8,
            (total_body & 0x7F) as u8,
        ]);
        tag.extend_from_slice(b"APIC");
        tag.extend_from_slice(&frame_len.to_be_bytes());
        tag.extend_from_slice(&[0x00, 0x00]);
        tag.extend_from_slice(&apic_body);

        assert_eq!(find_broken_id3v23_apic_offsets(&tag), vec![20]);
        tag[20] = 0x00; // patched to Latin-1
        assert!(find_broken_id3v23_apic_offsets(&tag).is_empty());
    }

    #[test]
    fn mp3_metadata_edit_roundtrip_if_provided() {
        let Ok(dir) = std::env::var("GLASSPLAYER_TEST_MP3_DIR") else {
            return;
        };
        let cover_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("icons/128x128.png");
        let pic = load_picture_from_file(&cover_path.to_string_lossy()).expect("load pic");
        for entry in std::fs::read_dir(&dir).expect("read_dir") {
            let path = entry.expect("entry").path();
            if path.extension().and_then(|e| e.to_str()) != Some("mp3") {
                continue;
            }
            let p = path.to_string_lossy().to_string();
            let edit = MetaEdit {
                title: Some("Edited タイトル & Ελληνικά".into()),
                artist: Some("Test Artist".into()),
                album: Some("Test Album".into()),
                genre: Some("Electronic".into()),
                year: Some("2026".into()),
                track: Some("3".into()),
                cover_path: Some(cover_path.to_string_lossy().to_string()),
                remove_cover: None,
            };
            apply_edit(&p, &edit, Some(&pic))
                .unwrap_or_else(|e| panic!("apply_edit failed on {p}: {e}"));
            let m = meta_for(&p).unwrap_or_else(|e| panic!("meta_for failed on {p}: {e}"));
            assert_eq!(m.title, "Edited タイトル & Ελληνικά", "title mismatch on {p}");
            assert_eq!(m.artist, "Test Artist", "artist mismatch on {p}");
            assert_eq!(m.album, "Test Album", "album mismatch on {p}");
            assert_eq!(m.year, Some(2026), "year mismatch on {p}");
            assert_eq!(m.track, Some(3), "track mismatch on {p}");
            assert!(m.duration > 1.5, "duration broken on {p}: {}", m.duration);

            engine::verify_playable(&p)
                .unwrap_or_else(|e| panic!("verify_playable failed after edit on {p}: {e}"));
        }
    }
}
