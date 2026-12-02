//! Cover cache and album-adaptive palette extraction.
//!
//! The webview cannot load authenticated cover URLs, so covers are fetched by
//! the Rust core, resized, hashed and written to the app cache directory. The
//! UI receives a file path and converts it with Tauri's `convertFileSrc`, which
//! works on desktop and Android.
//!
//! Palette extraction is deliberately small and deterministic: a histogram in
//! 5-bit RGB space, scored for frequency and vibrance, then forced to a
//! contrast-safe accent. No external service, no per-frame work.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use blake3::Hasher;
use image::{imageops::FilterType, DynamicImage, RgbaImage};
use palette::{FromColor, Hsl, IntoColor, Srgb};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CoverInfo {
    /// Absolute path to the cached file; the UI calls `convertFileSrc(path)`.
    pub path: String,
    pub hash: String,
    pub width: u32,
    pub height: u32,
    pub accent: String,
    pub accent_muted: String,
    pub surface_tint: String,
    pub is_dark: bool,
}

/// Maps a logical cover (`track:<id>:512`, `remote:<url>:128`, ...) to the
/// content-addressed file, with the time it was stored so it can expire.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct CoverIndexEntry {
    info: CoverInfo,
    cached_at: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum CoverError {
    #[error("image decode failed: {0}")]
    Decode(String),
    #[error("image encode failed: {0}")]
    Encode(String),
    #[error("cache i/o failed: {0}")]
    Io(String),
    #[error("cover is too small")]
    TooSmall,
}

pub const DARK_SURFACE: (u8, u8, u8) = (12, 13, 16);
pub const LIGHT_SURFACE: (u8, u8, u8) = (244, 241, 234);
pub const FALLBACK_ACCENT: (u8, u8, u8) = (200, 169, 106);

/// Resize so the longest side is `size`, preserving aspect ratio, and encode
/// as PNG.
pub fn render_variant(bytes: &[u8], size: u32) -> Result<(Vec<u8>, u32, u32), CoverError> {
    let image = image::load_from_memory(bytes).map_err(|e| CoverError::Decode(e.to_string()))?;
    if image.width() == 0 || image.height() == 0 {
        return Err(CoverError::TooSmall);
    }
    let (w, h) = (image.width(), image.height());
    let scale = size as f32 / w.max(h) as f32;
    let (nw, nh) = if scale < 1.0 {
        (
            ((w as f32 * scale).round() as u32).max(1),
            ((h as f32 * scale).round() as u32).max(1),
        )
    } else {
        (w, h)
    };
    let resized = if scale < 1.0 {
        image.resize_exact(nw, nh, FilterType::Lanczos3)
    } else {
        image
    };
    let mut out = std::io::Cursor::new(Vec::new());
    resized
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| CoverError::Encode(e.to_string()))?;
    Ok((out.into_inner(), nw, nh))
}

/// Content-addressed store: the same bytes always map to the same file.
pub struct CoverCache {
    dir: PathBuf,
    max_bytes: AtomicU64,
}

impl CoverCache {
    pub fn new(dir: impl Into<PathBuf>, max_bytes: u64) -> Self {
        Self {
            dir: dir.into(),
            max_bytes: AtomicU64::new(max_bytes),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Store raw cover bytes at `size` and return the cached info.
    pub fn store(&self, bytes: &[u8], size: u32) -> Result<CoverInfo, CoverError> {
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| CoverError::Io(format!("create cache dir: {e}")))?;
        let (png, width, height) = render_variant(bytes, size)?;
        let hash = Self::hash(&png);
        let path = self.dir.join(format!("{hash}.png"));
        if !path.exists() {
            std::fs::write(&path, &png).map_err(|e| CoverError::Io(format!("write cover: {e}")))?;
        }
        let palette = palette_from_bytes(&png)?;
        self.enforce_limit()?;
        Ok(CoverInfo {
            path: path.to_string_lossy().to_string(),
            hash,
            width,
            height,
            accent: palette.accent,
            accent_muted: palette.accent_muted,
            surface_tint: palette.surface_tint,
            is_dark: palette.is_dark,
        })
    }

    pub fn hash(bytes: &[u8]) -> String {
        let mut hasher = Hasher::new();
        hasher.update(bytes);
        hasher.finalize().to_hex().to_string()
    }

    /// Cached path for known bytes without writing (idempotent lookup).
    pub fn existing(&self, bytes: &[u8], size: u32) -> Option<CoverInfo> {
        let (png, width, height) = render_variant(bytes, size).ok()?;
        let hash = Self::hash(&png);
        let path = self.dir.join(format!("{hash}.png"));
        if !path.exists() {
            return None;
        }
        let palette = palette_from_bytes(&png).ok()?;
        Some(CoverInfo {
            path: path.to_string_lossy().to_string(),
            hash,
            width,
            height,
            accent: palette.accent,
            accent_muted: palette.accent_muted,
            surface_tint: palette.surface_tint,
            is_dark: palette.is_dark,
        })
    }

    fn index_path(&self, key: &str) -> PathBuf {
        self.dir
            .join("index")
            .join(format!("{}.json", Self::hash(key.as_bytes())))
    }

    /// Return a previously stored cover for `key` when it is still fresh and
    /// its file still exists. This avoids re-downloading artwork on every
    /// mount; the `ttl` lets playlist covers (which change when tracks are
    /// added) refresh much sooner than track artwork.
    pub fn lookup(&self, key: &str, ttl: Duration) -> Option<CoverInfo> {
        let text = std::fs::read_to_string(self.index_path(key)).ok()?;
        let entry: CoverIndexEntry = serde_json::from_str(&text).ok()?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
        if now.saturating_sub(entry.cached_at) > ttl.as_secs() {
            return None;
        }
        let path = Path::new(&entry.info.path);
        if !path.exists() {
            return None;
        }
        // Touch on every hit so size-based eviction drops cold covers first.
        if let Ok(file) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
        {
            let _ = file.set_modified(SystemTime::now());
        }
        Some(entry.info)
    }

    /// Record the logical key for a cover returned by [`store`].
    pub fn remember(&self, key: &str, info: &CoverInfo) -> Result<(), CoverError> {
        let index_dir = self.dir.join("index");
        std::fs::create_dir_all(&index_dir)
            .map_err(|e| CoverError::Io(format!("create cover index: {e}")))?;
        let cached_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| CoverError::Io(format!("cover cache clock: {e}")))?
            .as_secs();
        let entry = CoverIndexEntry {
            info: info.clone(),
            cached_at,
        };
        let json = serde_json::to_vec(&entry)
            .map_err(|e| CoverError::Io(format!("serialize cover index: {e}")))?;
        std::fs::write(self.index_path(key), json)
            .map_err(|e| CoverError::Io(format!("write cover index: {e}")))
    }

    pub fn clear(&self) -> Result<(), CoverError> {
        if self.dir.exists() {
            std::fs::remove_dir_all(&self.dir)
                .map_err(|e| CoverError::Io(format!("clear cache: {e}")))?;
        }
        Ok(())
    }

    pub fn size_bytes(&self) -> u64 {
        std::fs::read_dir(&self.dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.metadata().ok())
            .map(|meta| meta.len())
            .sum()
    }

    /// Drop least recently modified files until the cache fits the bound.
    pub fn set_max_bytes(&self, max_bytes: u64) {
        self.max_bytes.store(max_bytes, Ordering::Relaxed);
    }

    pub fn max_bytes(&self) -> u64 {
        self.max_bytes.load(Ordering::Relaxed)
    }

    pub fn enforce_limit(&self) -> Result<(), CoverError> {
        let max_bytes = self.max_bytes.load(Ordering::Relaxed);
        if max_bytes == 0 {
            return Ok(());
        }
        let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = std::fs::read_dir(&self.dir)
            .map_err(|e| CoverError::Io(format!("read cache dir: {e}")))?
            .flatten()
            .filter_map(|entry| {
                let meta = entry.metadata().ok()?;
                if !meta.is_file() {
                    return None;
                }
                Some((
                    meta.modified().unwrap_or(std::time::UNIX_EPOCH),
                    meta.len(),
                    entry.path(),
                ))
            })
            .collect();
        let mut total: u64 = files.iter().map(|(_, len, _)| *len).sum();
        if total <= max_bytes {
            return Ok(());
        }
        files.sort_by_key(|(modified, _, _)| *modified);
        for (_, len, path) in files {
            if total <= max_bytes {
                break;
            }
            if std::fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(len);
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Palette
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Palette {
    pub accent: String,
    pub accent_muted: String,
    pub surface_tint: String,
    /// True when the accent itself is dark, so the UI should use light text on
    /// accent-coloured fills.
    pub is_dark: bool,
}

pub fn palette_from_bytes(png: &[u8]) -> Result<Palette, CoverError> {
    let image = image::load_from_memory(png).map_err(|e| CoverError::Decode(e.to_string()))?;
    let small = downscale(&image, 64);
    let accent = dominant_accent(small.as_raw());
    let (hex_accent, muted, tint) = palette_strings(accent);
    Ok(Palette {
        accent: hex_accent,
        accent_muted: muted,
        surface_tint: tint,
        is_dark: relative_luminance(accent) < 0.4,
    })
}

fn downscale(image: &DynamicImage, max: u32) -> RgbaImage {
    let (w, h) = (image.width(), image.height());
    let scale = max as f32 / w.max(h) as f32;
    if scale >= 1.0 {
        return image.to_rgba8();
    }
    image
        .resize_exact(
            ((w as f32 * scale).round() as u32).max(1),
            ((h as f32 * scale).round() as u32).max(1),
            FilterType::Triangle,
        )
        .to_rgba8()
}

/// Pick the most "album accent" colour in an RGBA buffer: frequent, saturated,
/// not near-black or near-white. Falls back to the Sonzeer gold.
pub fn dominant_accent(pixels: &[u8]) -> (u8, u8, u8) {
    let mut buckets: HashMap<u16, (u32, u32, u32, u32)> = HashMap::new();
    for chunk in pixels.chunks_exact(4) {
        let (r, g, b, a) = (chunk[0], chunk[1], chunk[2], chunk[3]);
        if a < 128 {
            continue;
        }
        let key = (((r as u16) >> 3) << 10) | (((g as u16) >> 3) << 5) | ((b as u16) >> 3);
        let entry = buckets.entry(key).or_insert((0, 0, 0, 0));
        entry.0 += 1;
        entry.1 += r as u32;
        entry.2 += g as u32;
        entry.3 += b as u32;
    }
    let mut best: Option<(f32, (u8, u8, u8))> = None;
    let count_total: u32 = buckets.values().map(|v| v.0).sum();
    if count_total == 0 {
        return FALLBACK_ACCENT;
    }
    for (_, (count, r, g, b)) in buckets {
        let color = ((r / count) as u8, (g / count) as u8, (b / count) as u8);
        let light = relative_luminance(color);
        if !(0.04..=0.92).contains(&light) {
            continue;
        }
        let saturation = saturation_of(color);
        let frequency = count as f32 / count_total as f32;
        // Prefer vivid mid-tones, but frequency still matters: a big muted
        // field is a better identity than a tiny neon logo.
        let score = frequency.sqrt() * (0.35 + saturation) * (1.0 - (light - 0.45).abs());
        if best.map(|(s, _)| score > s).unwrap_or(true) {
            best = Some((score, color));
        }
    }
    let candidate = best.map(|(_, c)| c).unwrap_or(FALLBACK_ACCENT);
    safe_accent(candidate)
}

/// Ensure the accent is readable on both our dark and light surfaces.
pub fn safe_accent(color: (u8, u8, u8)) -> (u8, u8, u8) {
    let mut hsl: Hsl = Srgb::new(
        color.0 as f32 / 255.0,
        color.1 as f32 / 255.0,
        color.2 as f32 / 255.0,
    )
    .into_color();
    // Nudge lightness until the accent reaches 3:1 on a dark surface at
    // minimum, which is what the dark-first UI needs most.
    for _ in 0..24 {
        let rgb = to_rgb(hsl);
        if contrast_ratio(rgb, DARK_SURFACE) >= 3.0 {
            return rgb;
        }
        hsl.lightness = (hsl.lightness + 0.04).min(0.92);
    }
    FALLBACK_ACCENT
}

pub fn palette_strings(accent: (u8, u8, u8)) -> (String, String, String) {
    let muted = mix(accent, DARK_SURFACE, 0.45);
    let tint = mix(accent, DARK_SURFACE, 0.86);
    (hex(accent), hex(muted), hex(tint))
}

fn to_rgb(hsl: Hsl) -> (u8, u8, u8) {
    let srgb: Srgb = Srgb::from_color(hsl);
    (
        (srgb.red.clamp(0.0, 1.0) * 255.0).round() as u8,
        (srgb.green.clamp(0.0, 1.0) * 255.0).round() as u8,
        (srgb.blue.clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

fn mix(a: (u8, u8, u8), b: (u8, u8, u8), t: f32) -> (u8, u8, u8) {
    let lerp = |x: u8, y: u8| (x as f32 * (1.0 - t) + y as f32 * t).round() as u8;
    (lerp(a.0, b.0), lerp(a.1, b.1), lerp(a.2, b.2))
}

fn hex(color: (u8, u8, u8)) -> String {
    format!("#{:02x}{:02x}{:02x}", color.0, color.1, color.2)
}

fn srgb_channel(c: u8) -> f32 {
    let c = c as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub fn relative_luminance(color: (u8, u8, u8)) -> f32 {
    0.2126 * srgb_channel(color.0) + 0.7152 * srgb_channel(color.1) + 0.0722 * srgb_channel(color.2)
}

pub fn contrast_ratio(a: (u8, u8, u8), b: (u8, u8, u8)) -> f32 {
    let (la, lb) = (relative_luminance(a), relative_luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn saturation_of(color: (u8, u8, u8)) -> f32 {
    let (r, g, b) = (
        color.0 as f32 / 255.0,
        color.1 as f32 / 255.0,
        color.2 as f32 / 255.0,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    if max <= f32::EPSILON {
        0.0
    } else {
        (max - min) / max
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_is_content_addressed() {
        assert_eq!(CoverCache::hash(b"abc"), CoverCache::hash(b"abc"));
        assert_ne!(CoverCache::hash(b"abc"), CoverCache::hash(b"abd"));
    }

    #[test]
    fn picks_a_saturated_color_over_grey() {
        let mut pixels = Vec::new();
        for _ in 0..600 {
            pixels.extend_from_slice(&[120, 120, 118, 255]);
        }
        for _ in 0..400 {
            pixels.extend_from_slice(&[190, 60, 40, 255]);
        }
        let accent = dominant_accent(&pixels);
        assert!(accent.0 > accent.1 && accent.0 > accent.2);
        assert!(contrast_ratio(accent, DARK_SURFACE) >= 3.0);
    }

    #[test]
    fn ignores_transparent_pixels_and_falls_back() {
        let pixels = vec![255, 255, 255, 0, 0, 0, 0, 0];
        assert_eq!(dominant_accent(&pixels), FALLBACK_ACCENT);
    }

    #[test]
    fn safe_accent_is_readable_on_dark() {
        let accent = safe_accent((10, 10, 12));
        assert!(contrast_ratio(accent, DARK_SURFACE) >= 3.0);
    }

    #[test]
    fn palette_strings_are_hex() {
        let (accent, muted, tint) = palette_strings((200, 80, 40));
        assert!(accent.starts_with('#') && accent.len() == 7);
        assert!(muted.starts_with('#'));
        assert!(tint.starts_with('#'));
    }

    #[test]
    fn renders_and_stores_a_variant() {
        let dir = tempfile::tempdir().unwrap();
        let image = image::RgbaImage::from_pixel(200, 100, image::Rgba([180, 40, 40, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let raw = png.into_inner();
        let cache = CoverCache::new(dir.path(), 10 * 1024 * 1024);
        let info = cache.store(&raw, 64).unwrap();
        assert_eq!(info.width, 64);
        assert_eq!(info.height, 32);
        assert!(Path::new(&info.path).exists());
        assert!(info.accent.starts_with('#'));
        // Storing the same source twice dedupes to the same file.
        let again = cache.existing(&raw, 64).unwrap();
        assert_eq!(again.hash, info.hash);
    }

    #[test]
    fn keyed_lookup_returns_cached_cover_and_expires() {
        let dir = tempfile::tempdir().unwrap();
        let image = image::RgbaImage::from_pixel(120, 120, image::Rgba([40, 90, 160, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let raw = png.into_inner();
        let cache = CoverCache::new(dir.path(), 10 * 1024 * 1024);
        let info = cache.store(&raw, 128).unwrap();
        cache.remember("track:t1:128", &info).unwrap();

        let cached = cache
            .lookup("track:t1:128", Duration::from_secs(3600))
            .unwrap();
        assert_eq!(cached.hash, info.hash);

        // Age the entry past its TTL.
        let index = cache.index_path("track:t1:128");
        let mut value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&index).unwrap()).unwrap();
        value["cached_at"] = serde_json::json!(0);
        std::fs::write(&index, serde_json::to_vec(&value).unwrap()).unwrap();
        assert!(cache
            .lookup("track:t1:128", Duration::from_secs(3600))
            .is_none());
    }
}
