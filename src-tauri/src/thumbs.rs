//! Fast disk-cached 320x320 JPEG thumbnails and validated cover art embedding.
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageFormat, codecs::jpeg::JpegEncoder, imageops::FilterType};
use lofty::picture::{MimeType, Picture, PictureType};
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    io::Cursor,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

pub const MAX_COVER_BYTES: usize = 10 * 1024 * 1024;
const THUMB_SIZE: u32 = 320;
const THUMB_CACHE_VER: u8 = 2;
const IMAGE_EXTS: [&str; 5] = ["jpg", "jpeg", "png", "webp", "gif"];

pub fn safe_mime(mime: Option<&MimeType>) -> Option<(&'static str, &'static str)> {
    match mime.map(|m| m.as_str()) {
        Some("image/jpeg") => Some(("image/jpeg", "jpg")),
        Some("image/png") => Some(("image/png", "png")),
        Some("image/webp") => Some(("image/webp", "webp")),
        Some("image/gif") => Some(("image/gif", "gif")),
        _ => None,
    }
}

fn cache_key(path: &str) -> Option<String> {
    let m = std::fs::metadata(path).ok()?;
    if !m.is_file() {
        return None;
    }
    let mtime = m
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut h = DefaultHasher::new();
    THUMB_CACHE_VER.hash(&mut h);
    THUMB_SIZE.hash(&mut h);
    path.hash(&mut h);
    m.len().hash(&mut h);
    mtime.hash(&mut h);
    Some(format!("v{THUMB_CACHE_VER}_{:016x}", h.finish()))
}

fn thumb_path(cache_dir: &Path, key: &str) -> PathBuf {
    cache_dir.join(format!("{key}.jpg"))
}

/// Returns a crisp 320x320 JPEG data URI for `path`, serving from `cache_dir` when warm.
pub fn get_or_build_thumb<F>(cache_dir: &Path, path: &str, read_pic: F) -> Option<String>
where
    F: FnOnce() -> Option<Vec<u8>>,
{
    let key = cache_key(path)?;
    let cached = thumb_path(cache_dir, &key);
    if let Ok(bytes) = std::fs::read(&cached)
        && !bytes.is_empty()
    {
        return Some(format!("data:image/jpeg;base64,{}", STANDARD.encode(bytes)));
    }

    let raw = read_pic()?;
    if raw.len() > MAX_COVER_BYTES {
        return None;
    }

    let img = image::load_from_memory(&raw).ok()?;
    // Resize directly to fill without an intermediate thumbnail() pass so non-square covers
    // (e.g. 16:9 artwork) stay sharp instead of downscaling and upscaling back up.
    let small = img
        .resize_to_fill(THUMB_SIZE, THUMB_SIZE, FilterType::CatmullRom)
        .to_rgb8();

    let mut out = Vec::with_capacity(16 * 1024);
    let mut enc = JpegEncoder::new_with_quality(&mut out, 88);
    enc.encode_image(&small).ok()?;

    let _ = std::fs::create_dir_all(cache_dir);
    let _ = std::fs::write(&cached, &out);

    Some(format!("data:image/jpeg;base64,{}", STANDARD.encode(out)))
}

/// Validates a user-selected image file and returns a `lofty::picture::Picture`
/// ready to embed as `CoverFront`.
pub fn load_picture_from_file(path: &str) -> Result<Picture, String> {
    if path.is_empty() || path.contains('\0') {
        return Err("Invalid image path".into());
    }
    if path.starts_with(r"\\.\") || path.starts_with(r"\\?\GLOBALROOT") {
        return Err("Device paths are not allowed".into());
    }
    let p = Path::new(path);
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    if !IMAGE_EXTS.contains(&ext.as_str()) {
        return Err("Cover image must be JPG, PNG, WebP, or GIF".into());
    }
    let meta = std::fs::metadata(p).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("Cover path is not a regular file".into());
    }
    if meta.len() as usize > MAX_COVER_BYTES {
        return Err("Cover image is too large (max 10 MB)".into());
    }

    let raw = std::fs::read(p).map_err(|e| e.to_string())?;
    let format = image::guess_format(&raw).map_err(|_| "Unrecognized image file".to_string())?;
    // Decode to verify integrity; convert WebP/GIF or oversized images (> 1200px) to JPEG for
    // universal player & Windows Explorer compatibility.
    let img = image::load_from_memory(&raw).map_err(|_| "Invalid or corrupted image".to_string())?;
    let (data, mime) = match format {
        ImageFormat::Jpeg if img.width() <= 1200 && img.height() <= 1200 => (raw, MimeType::Jpeg),
        ImageFormat::Png if img.width() <= 1200 && img.height() <= 1200 => (raw, MimeType::Png),
        _ => {
            let resized = if img.width() > 1200 || img.height() > 1200 {
                img.resize(1200, 1200, FilterType::Lanczos3)
            } else {
                img
            };
            let rgb = resized.to_rgb8();
            let mut buf = Cursor::new(Vec::new());
            let mut enc = JpegEncoder::new_with_quality(&mut buf, 90);
            enc.encode_image(&rgb).map_err(|e| e.to_string())?;
            (buf.into_inner(), MimeType::Jpeg)
        }
    };

    Ok(Picture::new_unchecked(
        PictureType::CoverFront,
        Some(mime),
        Some(String::new()),
        data,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_mime_rejects_svg_and_unknown() {
        assert_eq!(safe_mime(Some(&MimeType::Jpeg)), Some(("image/jpeg", "jpg")));
        assert_eq!(safe_mime(Some(&MimeType::Png)), Some(("image/png", "png")));
        assert_eq!(
            safe_mime(Some(&MimeType::Unknown("image/svg+xml".into()))),
            None
        );
        assert_eq!(
            safe_mime(Some(&MimeType::Unknown(
                "image/png); background: url(https://evil.example".into()
            ))),
            None
        );
        assert_eq!(safe_mime(None), None);
    }
}
