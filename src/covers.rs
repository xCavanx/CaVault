//! Cover-art cache. Every cover is stored as a downscaled JPEG in `<data>/covers/<key>.jpg`
//! (key = `g-<game id>` or `w-<wish id>`), with a `<key>.src` file remembering which URL it came from,
//! so that a changed cover on another device is noticed and re-downloaded.

use crate::net;
use std::path::{Path, PathBuf};

const MAX_W: u32 = 480;
const MAX_H: u32 = 720;

pub fn path(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("{key}.jpg"))
}

fn marker(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("{key}.src"))
}

/// True when `url` is set but the cached file is missing or came from a different URL.
pub fn needs_download(dir: &Path, key: &str, url: &str) -> bool {
    if url.trim().is_empty() {
        return false;
    }
    !path(dir, key).exists() || std::fs::read_to_string(marker(dir, key)).map(|s| s.trim() != url).unwrap_or(true)
}

pub fn remove(dir: &Path, key: &str) {
    let _ = std::fs::remove_file(path(dir, key));
    let _ = std::fs::remove_file(marker(dir, key));
}

/// Decode any supported image, shrink it, and re-encode as JPEG.
pub fn normalise(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory(bytes).map_err(|e| format!("not a usable image: {e}"))?;
    let img = if img.width() > MAX_W || img.height() > MAX_H {
        img.resize(MAX_W, MAX_H, image::imageops::FilterType::Lanczos3)
    } else {
        img
    };
    let rgb = img.to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88)
        .encode_image(&rgb)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

fn store(dir: &Path, key: &str, bytes: &[u8], src: &str) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let jpg = normalise(bytes)?;
    std::fs::write(path(dir, key), jpg).map_err(|e| e.to_string())?;
    let _ = std::fs::write(marker(dir, key), src);
    Ok(())
}

/// Try each candidate URL in order; the first that yields a valid image wins. Returns the winning URL.
pub fn download(dir: &Path, key: &str, candidates: &[String]) -> Result<String, String> {
    let mut last = "no cover URL".to_string();
    for url in candidates.iter().filter(|u| !u.trim().is_empty()) {
        match net::get_bytes(url, 12 * 1024 * 1024).and_then(|b| store(dir, key, &b, url).map(|_| ())) {
            Ok(()) => return Ok(url.clone()),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// Use an image from disk as the cover (device-local: it cannot be synced, only URLs can).
pub fn import_file(dir: &Path, key: &str, file: &Path) -> Result<(), String> {
    let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    store(dir, key, &bytes, "")
}

pub fn is_image_path(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_bytes(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([200, 30, 30, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn normalise_downscales_and_converts() {
        let jpg = normalise(&png_bytes(1920, 1080)).unwrap();
        let img = image::load_from_memory(&jpg).unwrap();
        assert!(img.width() <= MAX_W && img.height() <= MAX_H);
        assert_eq!(img.width(), 480); // 16:9 -> limited by width
        assert!(normalise(b"definitely not an image").is_err());
    }

    #[test]
    fn marker_tracks_source_url() {
        let d = std::env::temp_dir().join(format!("cavault-cov-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        assert!(!needs_download(&d, "g-x", "")); // no URL -> nothing to fetch
        assert!(needs_download(&d, "g-x", "http://a/1.png"));
        store(&d, "g-x", &png_bytes(10, 10), "http://a/1.png").unwrap();
        assert!(!needs_download(&d, "g-x", "http://a/1.png"));
        assert!(needs_download(&d, "g-x", "http://a/2.png")); // changed on another device
        std::fs::remove_dir_all(&d).unwrap();
    }
}
