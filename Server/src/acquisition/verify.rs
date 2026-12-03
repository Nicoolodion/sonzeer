//! Audio verification, container normalization and FLAC tagging.
//!
//! ffprobe/ffmpeg are blocking subprocesses; callers run these under
//! `spawn_blocking`-style isolation via the ffmpeg semaphore and tokio's
//! process API.

use std::path::Path;
use std::process::Stdio;

use anyhow::{anyhow, Result};
use tokio::process::Command;

use crate::acquisition::identity::Track;
use crate::config::Config;

const LOSSLESS_CODECS: &[&str] = &[
    "flac", "alac", "ape", "wavpack", "tta", "dsd_lsbf", "dsd_msbf", "shorten", "truehd", "mlp",
];

const CONVERT_TO_FLAC: &[&str] = &["ape", "wavpack", "tta", "alac", "aiff", "shorten", "wav"];

#[derive(Debug, Clone, Default)]
pub struct Probe {
    pub ok: bool,
    pub error: Option<String>,
    pub codec: Option<String>,
    pub lossless: bool,
    pub bit_depth: Option<i32>,
    pub sample_rate: Option<i32>,
    pub channels: Option<i32>,
    pub duration: f64,
    pub bit_rate: Option<i64>,
    pub size: i64,
}

pub async fn probe(cfg: &Config, path: &Path) -> Probe {
    let output = Command::new(&cfg.ffprobe)
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await;
    let output = match output {
        Ok(o) => o,
        Err(e) => {
            return Probe {
                ok: false,
                error: Some(format!("ffprobe not runnable: {e}")),
                ..Default::default()
            }
        }
    };
    if !output.status.success() {
        return Probe {
            ok: false,
            error: Some(
                String::from_utf8_lossy(&output.stderr)
                    .trim()
                    .chars()
                    .take(300)
                    .collect(),
            ),
            ..Default::default()
        };
    }
    let value: serde_json::Value = match serde_json::from_slice(&output.stdout) {
        Ok(v) => v,
        Err(e) => {
            return Probe {
                ok: false,
                error: Some(format!("unparseable ffprobe output: {e}")),
                ..Default::default()
            }
        }
    };
    let stream = value
        .get("streams")
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            arr.iter()
                .find(|s| s.get("codec_type").and_then(|v| v.as_str()) == Some("audio"))
        });
    let Some(stream) = stream else {
        return Probe {
            ok: false,
            error: Some("no audio stream".into()),
            ..Default::default()
        };
    };
    let codec = stream
        .get("codec_name")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let lossless = codec
        .as_deref()
        .map(|c| LOSSLESS_CODECS.contains(&c) || c.starts_with("pcm_"))
        .unwrap_or(false);

    let bit_depth = ["bits_per_raw_sample", "bits_per_sample"]
        .iter()
        .find_map(|key| as_i32(stream.get(*key)));

    let format = value.get("format");
    let duration = format
        .and_then(|f| f.get("duration"))
        .and_then(|v| v.as_str())
        .and_then(|v| v.parse::<f64>().ok())
        .or_else(|| {
            stream
                .get("duration")
                .and_then(|v| v.as_str())
                .and_then(|v| v.parse::<f64>().ok())
        })
        .unwrap_or(0.0);
    let bit_rate = format
        .and_then(|f| f.get("bit_rate"))
        .and_then(|v| v.as_str())
        .and_then(|v| v.parse::<i64>().ok());
    let size = format
        .and_then(|f| f.get("size"))
        .and_then(|v| v.as_str())
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(0);

    Probe {
        ok: true,
        error: None,
        codec,
        lossless,
        bit_depth,
        sample_rate: as_i32(stream.get("sample_rate")),
        channels: as_i32(stream.get("channels")),
        duration,
        bit_rate,
        size,
    }
}

fn as_i32(value: Option<&serde_json::Value>) -> Option<i32> {
    match value? {
        serde_json::Value::Number(n) => n.as_i64().and_then(|v| i32::try_from(v).ok()),
        serde_json::Value::String(s) => s.parse::<i32>().ok(),
        _ => None,
    }
}

/// Full decode test: catches truncated transfers.
pub async fn integrity(cfg: &Config, path: &Path) -> (bool, String) {
    let output = Command::new(&cfg.ffmpeg)
        .args(["-v", "error", "-i"])
        .arg(path)
        .args(["-f", "null", "-"])
        .output()
        .await;
    match output {
        Ok(o) => {
            let err = String::from_utf8_lossy(&o.stderr).trim().to_string();
            (
                o.status.success() && err.is_empty(),
                err.chars().take(300).collect(),
            )
        }
        Err(e) => (false, format!("ffmpeg not runnable: {e}")),
    }
}

pub async fn transcode(cfg: &Config, src: &Path, dest: &Path, sample_fmt: Option<&str>) -> bool {
    let mut cmd = Command::new(&cfg.ffmpeg);
    cmd.args(["-y", "-v", "error", "-i"]).arg(src);
    if let Some(fmt) = sample_fmt {
        cmd.args(["-sample_fmt", fmt]);
    }
    cmd.args(["-c:a", "flac", "-compression_level", "8"])
        .arg(dest);
    match cmd.output().await {
        Ok(o) => {
            o.status.success()
                && tokio::fs::metadata(dest)
                    .await
                    .map(|m| m.len() > 1024)
                    .unwrap_or(false)
        }
        Err(_) => false,
    }
}

/// Ensure the file is a real FLAC; returns (path, converted).
pub async fn normalise(cfg: &Config, path: &Path) -> Result<(std::path::PathBuf, bool)> {
    let pr = probe(cfg, path).await;
    if !pr.ok || pr.codec.as_deref() == Some("flac") {
        return Ok((path.to_path_buf(), false));
    }
    let Some(codec) = pr.codec.as_deref() else {
        return Ok((path.to_path_buf(), false));
    };
    if !CONVERT_TO_FLAC.contains(&codec) {
        return Ok((path.to_path_buf(), false));
    }
    let tmp = path.with_extension("conv.flac");
    if !transcode(cfg, path, &tmp, None).await {
        return Ok((path.to_path_buf(), false));
    }
    tokio::fs::rename(&tmp, path).await.ok();
    Ok((path.to_path_buf(), true))
}

pub fn duration_drift(actual: f64, expected: f64) -> f64 {
    if expected <= 0.0 {
        0.0
    } else {
        (actual - expected).abs()
    }
}

/// Best-effort canonical tags. Uses ffmpeg's FLAC muxer so the file stays a
/// single valid container; embedded cover art is attempted and skipped if the
/// build does not support attached pictures for FLAC.
pub async fn tag(
    cfg: &Config,
    path: &Path,
    track: &Track,
    extra: &[(String, String)],
    cover: Option<(&[u8], &str)>,
) -> Result<()> {
    let tag_path = path.with_extension("tagged.flac");
    let cover_path = path.with_extension("cover.img");

    let mut cmd = Command::new(&cfg.ffmpeg);
    cmd.args(["-y", "-v", "error", "-i"]).arg(path);
    let mut have_cover = false;
    if let Some((bytes, _mime)) = cover {
        if !bytes.is_empty() {
            tokio::fs::write(&cover_path, bytes).await?;
            cmd.arg("-i").arg(&cover_path);
            have_cover = true;
        }
    }
    cmd.args(["-map", "0:a"]);
    if have_cover {
        cmd.args([
            "-map",
            "1:v",
            "-c:v",
            "copy",
            "-disposition:v",
            "attached_pic",
        ]);
    }
    cmd.args(["-c:a", "copy"]);
    let mut metadata = vec![
        ("title".to_string(), track.title.clone()),
        ("artist".to_string(), track.artist.clone()),
    ];
    if !track.album.is_empty() {
        metadata.push(("album".to_string(), track.album.clone()));
    }
    if !track.isrc.is_empty() {
        metadata.push(("isrc".to_string(), track.isrc.clone()));
    }
    if let Some(no) = track.track_no {
        metadata.push(("tracknumber".to_string(), no.to_string()));
    }
    if !track.year.is_empty() {
        metadata.push(("date".to_string(), track.year.clone()));
    }
    if !track.cover.is_empty() {
        metadata.push(("cover_url".to_string(), track.cover.clone()));
    }
    metadata.extend(extra.iter().cloned());
    for (key, value) in &metadata {
        cmd.arg("-metadata").arg(format!("{key}={value}"));
    }
    cmd.arg("-f").arg("flac").arg(&tag_path);

    let first = cmd.status().await;
    let ok = matches!(first, Ok(s) if s.success()) && tag_path.is_file();

    if ok {
        tokio::fs::rename(&tag_path, path).await?;
    } else if have_cover {
        // Retry without the cover stream.
        let _ = tokio::fs::remove_file(&tag_path).await;
        let mut retry = Command::new(&cfg.ffmpeg);
        retry.args(["-y", "-v", "error", "-i"]).arg(path);
        retry.args(["-map", "0:a", "-c:a", "copy"]);
        for (key, value) in &metadata {
            retry.arg("-metadata").arg(format!("{key}={value}"));
        }
        retry.arg("-f").arg("flac").arg(&tag_path);
        if matches!(retry.status().await, Ok(s) if s.success()) && tag_path.is_file() {
            tokio::fs::rename(&tag_path, path).await?;
        }
    }
    let _ = tokio::fs::remove_file(&cover_path).await;
    Ok(())
}

/// Add dense FLAC seek points so Symphonia can jump via the SEEKTABLE index
/// instead of binary-searching the whole file over HTTP. ffmpeg's FLAC muxer
/// drops the source seek table while tagging, which made long seeks take
/// seconds. This is metadata-only and does not re-encode audio.
pub async fn add_seekpoints(path: &Path) -> bool {
    match Command::new("metaflac")
        .arg("--add-seekpoint=0.5s")
        .arg(path)
        .status()
        .await
    {
        Ok(status) => status.success(),
        Err(error) => {
            tracing::debug!(%error, "metaflac unavailable; skipping seek points");
            false
        }
    }
}

/// Optional chromaprint fingerprint; returns None when `fpcalc` is absent.
pub async fn fingerprint(path: &Path, seconds: u32) -> Option<String> {
    let output = Command::new("fpcalc")
        .args(["-raw", "-length", &seconds.to_string()])
        .arg(path)
        .output()
        .await
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("FINGERPRINT=").map(str::to_string))
}

pub fn quality_tier(is_lossless: bool, bit_depth: Option<i32>, provenance: &str) -> &'static str {
    if provenance != "lossless" {
        return if is_lossless { "transcoded" } else { "lossy" };
    }
    match bit_depth {
        Some(d) if d > 16 => "hires_lossless",
        _ => "cd_lossless",
    }
}

pub fn is_lossy_extension(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).map(|e| e.to_lowercase()),
        Some(ref e) if matches!(e.as_str(), "mp3" | "m4a" | "aac" | "ogg" | "opus" | "wma" | "mpc")
    )
}

pub fn require_ok(pr: &Probe) -> Result<()> {
    if pr.ok {
        Ok(())
    } else {
        Err(anyhow!(
            "unreadable audio: {}",
            pr.error.clone().unwrap_or_default()
        ))
    }
}
