//! Atomic JSON storage for library paths, watched folders, favorites/playlists, and session state.
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

static WRITE_SEQ: AtomicUsize = AtomicUsize::new(0);

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub paths: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Collections {
    pub favorites: Vec<String>,
    pub playlists: Vec<Playlist>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Session {
    pub queue_paths: Vec<String>,
    pub current_path: Option<String>,
    pub pos: f64,
    pub shuffle: bool,
    pub repeat: String,
}

pub fn atomic_write(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let seq = WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "file".into());
    let tmp = path.with_file_name(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));
    if let Err(e) = std::fs::write(&tmp, data) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    if std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(path);
        if let Err(e) = std::fs::rename(&tmp, path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e.to_string());
        }
    }
    Ok(())
}

pub fn read_json<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> T {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let json = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    atomic_write(path, &json)
}

pub fn data_file(app: &tauri::AppHandle, name: &str) -> Result<PathBuf, String> {
    use tauri::Manager;
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join(name))
}
