//! Native Windows System Media Transport Controls (SMTC) integration.
//!
//! Supports metadata, album art, interactive timeline/seek slider, media keys,
//! and two-way Shuffle + Repeat mode synchronization.

use std::{
    path::PathBuf,
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tauri::AppHandle;

#[cfg(target_os = "windows")]
use tauri::Emitter;

#[cfg(target_os = "windows")]
use windows::{
    Foundation::{TimeSpan, TypedEventHandler},
    Media::{
        AutoRepeatModeChangeRequestedEventArgs, MediaPlaybackAutoRepeatMode, MediaPlaybackStatus,
        MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs,
        ShuffleEnabledChangeRequestedEventArgs, SystemMediaTransportControls,
        SystemMediaTransportControlsButton, SystemMediaTransportControlsButtonPressedEventArgs,
        SystemMediaTransportControlsDisplayUpdater, SystemMediaTransportControlsTimelineProperties,
    },
    Storage::StorageFile,
    Storage::Streams::RandomAccessStreamReference,
    Win32::{Foundation::HWND, System::WinRT::ISystemMediaTransportControlsInterop},
    core::{HSTRING, factory},
};

static COVER_COUNTER: AtomicUsize = AtomicUsize::new(0);

fn lock_or_recover<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(target_os = "windows")]
fn to_timespan(d: Duration) -> TimeSpan {
    // WinRT TimeSpan uses 100-nanosecond ticks.
    let ticks = d.as_nanos() / 100;
    TimeSpan {
        Duration: ticks.min(i64::MAX as u128) as i64,
    }
}

#[cfg(target_os = "windows")]
fn from_timespan(ts: TimeSpan) -> Duration {
    if ts.Duration <= 0 {
        Duration::ZERO
    } else {
        Duration::from_nanos((ts.Duration as u64).saturating_mul(100))
    }
}

#[cfg(target_os = "windows")]
struct Inner {
    controls: SystemMediaTransportControls,
    updater: SystemMediaTransportControlsDisplayUpdater,
    timeline: SystemMediaTransportControlsTimelineProperties,
    duration: Duration,
}

// SAFETY: WinRT agile SMTC COM objects are guarded by a Mutex in `Smtc`.
#[cfg(target_os = "windows")]
unsafe impl Send for Inner {}

pub struct TrackMeta<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub album: &'a str,
    pub duration: Duration,
    pub pos: Duration,
    pub playing: bool,
    pub cover_bytes: Option<(&'a [u8], &'a str)>,
}

pub struct Smtc {
    #[cfg(target_os = "windows")]
    inner: Mutex<Option<Inner>>,
    cover: Mutex<Option<PathBuf>>,
    cover_dir: PathBuf,
}

impl Smtc {
    #[cfg(target_os = "windows")]
    pub fn new(hwnd: Option<*mut std::ffi::c_void>, app: AppHandle, cover_dir: PathBuf) -> Self {
        let inner = hwnd.and_then(|raw| Self::init_win(raw, app).ok());
        Self {
            inner: Mutex::new(inner),
            cover: Mutex::new(None),
            cover_dir,
        }
    }

    #[cfg(not(target_os = "windows"))]
    pub fn new(_hwnd: Option<*mut std::ffi::c_void>, _app: AppHandle, cover_dir: PathBuf) -> Self {
        Self {
            cover: Mutex::new(None),
            cover_dir,
        }
    }

    #[cfg(target_os = "windows")]
    fn init_win(hwnd: *mut std::ffi::c_void, app: AppHandle) -> windows::core::Result<Inner> {
        let interop: ISystemMediaTransportControlsInterop =
            factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
        let controls: SystemMediaTransportControls =
            unsafe { interop.GetForWindow(HWND(hwnd)) }?;

        controls.SetIsEnabled(true)?;
        controls.SetIsPlayEnabled(true)?;
        controls.SetIsPauseEnabled(true)?;
        controls.SetIsStopEnabled(true)?;
        controls.SetIsNextEnabled(true)?;
        controls.SetIsPreviousEnabled(true)?;
        controls.SetIsFastForwardEnabled(true)?;
        controls.SetIsRewindEnabled(true)?;
        let _ = controls.SetShuffleEnabled(false);
        let _ = controls.SetAutoRepeatMode(MediaPlaybackAutoRepeatMode::None);
        let _ = controls.SetPlaybackRate(1.0);

        let updater = controls.DisplayUpdater()?;
        updater.SetType(MediaPlaybackType::Music)?;

        let timeline = SystemMediaTransportControlsTimelineProperties::new()?;

        // Hardware / flyout transport buttons
        {
            let h = app.clone();
            let handler = TypedEventHandler::<
                SystemMediaTransportControls,
                SystemMediaTransportControlsButtonPressedEventArgs,
            >::new(move |_, args| {
                let Some(args) = args.as_ref() else {
                    return Ok(());
                };
                let btn = args.Button()?;
                if btn == SystemMediaTransportControlsButton::Play {
                    let _ = h.emit("media-key", "play");
                } else if btn == SystemMediaTransportControlsButton::Pause {
                    let _ = h.emit("media-key", "pause");
                } else if btn == SystemMediaTransportControlsButton::Stop {
                    let _ = h.emit("media-key", "stop");
                } else if btn == SystemMediaTransportControlsButton::Next {
                    let _ = h.emit("media-key", "next");
                } else if btn == SystemMediaTransportControlsButton::Previous {
                    let _ = h.emit("media-key", "prev");
                } else if btn == SystemMediaTransportControlsButton::FastForward {
                    let _ = h.emit("media-seek-by", 10.0f64);
                } else if btn == SystemMediaTransportControlsButton::Rewind {
                    let _ = h.emit("media-seek-by", -10.0f64);
                }
                Ok(())
            });
            let _ = controls.ButtonPressed(&handler);
        }

        // Timeline seek slider drag
        {
            let h = app.clone();
            let handler = TypedEventHandler::<
                SystemMediaTransportControls,
                PlaybackPositionChangeRequestedEventArgs,
            >::new(move |_, args| {
                if let Some(args) = args.as_ref() {
                    let pos = from_timespan(args.RequestedPlaybackPosition()?);
                    let _ = h.emit("media-seek-to", pos.as_secs_f64());
                }
                Ok(())
            });
            let _ = controls.PlaybackPositionChangeRequested(&handler);
        }

        // Two-way Shuffle toggle from Windows flyouts / media controllers
        {
            let h = app.clone();
            let handler = TypedEventHandler::<
                SystemMediaTransportControls,
                ShuffleEnabledChangeRequestedEventArgs,
            >::new(move |_, args| {
                if let Some(args) = args.as_ref() {
                    let enabled = args.RequestedShuffleEnabled()?;
                    let _ = h.emit("media-shuffle", enabled);
                }
                Ok(())
            });
            let _ = controls.ShuffleEnabledChangeRequested(&handler);
        }

        // Two-way Repeat mode toggle from Windows flyouts / media controllers
        {
            let h = app;
            let handler = TypedEventHandler::<
                SystemMediaTransportControls,
                AutoRepeatModeChangeRequestedEventArgs,
            >::new(move |_, args| {
                if let Some(args) = args.as_ref() {
                    let mode = match args.RequestedAutoRepeatMode()? {
                        MediaPlaybackAutoRepeatMode::Track => "one",
                        MediaPlaybackAutoRepeatMode::List => "all",
                        _ => "off",
                    };
                    let _ = h.emit("media-repeat", mode);
                }
                Ok(())
            });
            let _ = controls.AutoRepeatModeChangeRequested(&handler);
        }

        Ok(Inner {
            controls,
            updater,
            timeline,
            duration: Duration::ZERO,
        })
    }

    pub fn clear_cover(&self) {
        let mut old = lock_or_recover(&self.cover);
        if let Some(prev) = old.take() {
            let _ = std::fs::remove_file(prev);
        }
    }

    #[cfg(target_os = "windows")]
    pub fn set_playback(&self, playing: bool, pos: Duration) {
        if let Some(inner) = lock_or_recover(&self.inner).as_mut() {
            let status = if playing {
                MediaPlaybackStatus::Playing
            } else {
                MediaPlaybackStatus::Paused
            };
            let _ = inner.controls.SetPlaybackStatus(status);
            let clamped = if inner.duration > Duration::ZERO {
                pos.min(inner.duration)
            } else {
                pos
            };
            let _ = inner.timeline.SetPosition(to_timespan(clamped));
            let _ = inner.controls.UpdateTimelineProperties(&inner.timeline);
        }
    }

    #[cfg(not(target_os = "windows"))]
    pub fn set_playback(&self, _playing: bool, _pos: Duration) {}

    #[cfg(target_os = "windows")]
    pub fn set_stopped(&self) {
        if let Some(inner) = lock_or_recover(&self.inner).as_mut() {
            let _ = inner
                .controls
                .SetPlaybackStatus(MediaPlaybackStatus::Stopped);
            let _ = inner.timeline.SetPosition(TimeSpan { Duration: 0 });
            let _ = inner.controls.UpdateTimelineProperties(&inner.timeline);
        }
        self.clear_cover();
    }

    #[cfg(not(target_os = "windows"))]
    pub fn set_stopped(&self) {
        self.clear_cover();
    }

    #[cfg(target_os = "windows")]
    pub fn set_modes(&self, shuffle: bool, repeat: &str) {
        if let Some(inner) = lock_or_recover(&self.inner).as_mut() {
            let _ = inner.controls.SetShuffleEnabled(shuffle);
            let mode = match repeat {
                "one" => MediaPlaybackAutoRepeatMode::Track,
                "all" => MediaPlaybackAutoRepeatMode::List,
                _ => MediaPlaybackAutoRepeatMode::None,
            };
            let _ = inner.controls.SetAutoRepeatMode(mode);
        }
    }

    #[cfg(not(target_os = "windows"))]
    pub fn set_modes(&self, _shuffle: bool, _repeat: &str) {}

    #[cfg(target_os = "windows")]
    pub fn set_metadata(&self, meta: TrackMeta<'_>) {
        let cover_file = meta.cover_bytes.and_then(|(bytes, ext)| {
            let _ = std::fs::create_dir_all(&self.cover_dir);
            let n = COVER_COUNTER.fetch_add(1, Ordering::Relaxed);
            let file = self.cover_dir.join(format!(
                "glassplayer_cover_{}_{}.{}",
                std::process::id(),
                n,
                ext
            ));
            std::fs::write(&file, bytes).ok()?;
            Some(file)
        });

        if let Some(inner) = lock_or_recover(&self.inner).as_mut() {
            let _ = inner.updater.SetType(MediaPlaybackType::Music);
            if let Ok(props) = inner.updater.MusicProperties() {
                let _ = props.SetTitle(&HSTRING::from(meta.title));
                let _ = props.SetArtist(&HSTRING::from(meta.artist));
                let _ = props.SetAlbumTitle(&HSTRING::from(meta.album));
            }

            if let Some(ref file) = cover_file {
                let win_path = file
                    .to_string_lossy()
                    .replace('/', "\\")
                    .trim_start_matches(r"\\?\")
                    .to_string();
                let thumb = StorageFile::GetFileFromPathAsync(&HSTRING::from(win_path))
                    .and_then(|op| op.join())
                    .and_then(|sf| RandomAccessStreamReference::CreateFromFile(&sf));
                match thumb {
                    Ok(stream) => {
                        let _ = inner.updater.SetThumbnail(&stream);
                    }
                    Err(_) => {
                        let _ = inner.updater.SetThumbnail(None);
                    }
                }
            } else {
                let _ = inner.updater.SetThumbnail(None);
            }

            inner.duration = meta.duration;
            let clamped_pos = if meta.duration > Duration::ZERO {
                meta.pos.min(meta.duration)
            } else {
                meta.pos
            };
            let _ = inner.timeline.SetStartTime(TimeSpan { Duration: 0 });
            let _ = inner.timeline.SetMinSeekTime(TimeSpan { Duration: 0 });
            let _ = inner.timeline.SetEndTime(to_timespan(meta.duration));
            let _ = inner.timeline.SetMaxSeekTime(to_timespan(meta.duration));
            let _ = inner.timeline.SetPosition(to_timespan(clamped_pos));
            let _ = inner.controls.UpdateTimelineProperties(&inner.timeline);
            let _ = inner.controls.SetPlaybackStatus(if meta.playing {
                MediaPlaybackStatus::Playing
            } else {
                MediaPlaybackStatus::Paused
            });
            let _ = inner.updater.Update();
        }

        let mut old = lock_or_recover(&self.cover);
        if let Some(prev) = old.take() {
            let _ = std::fs::remove_file(prev);
        }
        *old = cover_file;
    }

    #[cfg(not(target_os = "windows"))]
    pub fn set_metadata(&self, _meta: TrackMeta<'_>) {}
}
