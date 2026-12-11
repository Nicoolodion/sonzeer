//! yt-dlp fallback tier (subprocess). Always lossy; the pipeline records the
//! true origin and transcodes to an honest 16-bit FLAC.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, Result};
use serde_json::Value;
use tokio::process::Command;

use crate::acquisition::identity::{fold, Track};
use crate::acquisition::providers::ProviderResult;
use crate::config::Config;
use crate::fuzzy::token_set_ratio;

const MAX_SEC: f64 = 15.0 * 60.0;
const SEARCH_TIMEOUT: Duration = Duration::from_secs(45);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
const BAD_TITLE: &[&str] = &["full album", "playlist", "mix", "compilation", "best of"];

pub struct YtDlp<'a> {
    pub cfg: &'a Config,
    pub workdir: &'a Path,
}

impl YtDlp<'_> {
    fn base_args(&self, cmd: &mut Command) {
        cmd.arg("--no-warnings").arg("--no-playlist");
        if let Some(cookies) = &self.cfg.ytdlp_cookies {
            if cookies.is_file() {
                cmd.arg("--cookies").arg(cookies);
            }
        }
        if let Some(proxy) = &self.cfg.ytdlp_proxy {
            cmd.arg("--proxy").arg(proxy);
        }
    }

    async fn search(&self, query: &str) -> Vec<Value> {
        let mut cmd = Command::new("yt-dlp");
        cmd.args(["--dump-single-json", "--flat-playlist", "-J"])
            .arg(query);
        self.base_args(&mut cmd);
        cmd.kill_on_drop(true);
        let output = match tokio::time::timeout(SEARCH_TIMEOUT, cmd.output()).await {
            Ok(Ok(o)) => o,
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "yt-dlp is not runnable");
                return Vec::new();
            }
            Err(_) => {
                tracing::warn!(
                    timeout_secs = SEARCH_TIMEOUT.as_secs(),
                    "yt-dlp search timed out"
                );
                return Vec::new();
            }
        };
        if !output.status.success() {
            tracing::warn!(
                stderr = %String::from_utf8_lossy(&output.stderr).chars().take(300).collect::<String>(),
                "yt-dlp search failed"
            );
            return Vec::new();
        }
        let value: Value = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
        value
            .get("entries")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
    }

    pub async fn fetch(
        &self,
        track: &Track,
        dest: &Path,
        note: &(dyn Fn(String) + Send + Sync),
    ) -> Result<Option<ProviderResult>> {
        let mut searches: Vec<(&str, String)> = Vec::new();
        if self.cfg.allow_youtube {
            searches.push((
                "youtube",
                format!("ytsearch8:{} {}", track.artist, track.title),
            ));
        }
        if self.cfg.allow_soundcloud {
            searches.push((
                "soundcloud",
                format!("scsearch8:{} {}", track.artist, track.title),
            ));
        }

        let mut best: Option<(f64, Value, &str)> = None;
        for (engine, query) in searches {
            for entry in self.search(&query).await {
                let Some(duration) = entry.get("duration").and_then(|v| v.as_f64()) else {
                    continue;
                };
                if duration > MAX_SEC {
                    continue;
                }
                let score = rank(track, &entry);
                if best.as_ref().map(|(s, _, _)| score > *s).unwrap_or(true) {
                    best = Some((score, entry, engine));
                }
            }
            if best.as_ref().map(|(s, _, _)| *s >= 0.85).unwrap_or(false) {
                break;
            }
        }
        let Some((score, entry, engine)) = best else {
            return Ok(None);
        };
        if score < 0.62 {
            return Ok(None);
        }
        let Some(url) = entry
            .get("webpage_url")
            .or_else(|| entry.get("url"))
            .and_then(|v| v.as_str())
        else {
            return Ok(None);
        };
        let title = entry
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        note(format!("{engine} {score:.2} · {title}"));

        tokio::fs::create_dir_all(self.workdir).await.ok();
        let template = format!("{}.%(ext)s", dest.display());
        let mut cmd = Command::new("yt-dlp");
        cmd.args(["-f", "bestaudio/best", "-o", &template, "--no-progress"])
            .arg(url);
        self.base_args(&mut cmd);
        cmd.kill_on_drop(true);
        let output = match tokio::time::timeout(DOWNLOAD_TIMEOUT, cmd.output()).await {
            Ok(Ok(o)) => o,
            Ok(Err(e)) => return Err(e.into()),
            Err(_) => {
                return Err(anyhow!(
                    "yt-dlp download timed out after {}s",
                    DOWNLOAD_TIMEOUT.as_secs()
                ))
            }
        };
        if !output.status.success() {
            return Ok(None);
        }

        let probe = dest.to_path_buf();
        let Some(downloaded) = tokio::task::spawn_blocking(move || find_output(&probe))
            .await
            .ok()
            .flatten()
        else {
            return Ok(None);
        };
        if downloaded != dest {
            tokio::fs::rename(&downloaded, dest).await?;
        }
        let ext = downloaded
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        let codec = match ext.as_str() {
            "m4a" | "mp4" => "aac",
            "webm" => "opus",
            "opus" => "opus",
            "mp3" => "mp3",
            "ogg" => "vorbis",
            "aac" => "aac",
            other => other,
        };
        Ok(Some(
            ProviderResult::new(dest.to_path_buf(), false, format!("yt-dlp/{engine}"), score)
                .with_detail(serde_json::json!({
                    "engine": engine,
                    "url": url,
                    "title": title,
                    "uploader": entry.get("uploader").or_else(|| entry.get("channel")),
                    "codec": codec,
                    "abr": abr_bps(entry.get("abr")),
                })),
        ))
    }
}

fn find_output(dest: &Path) -> Option<PathBuf> {
    if dest.is_file() {
        return Some(dest.to_path_buf());
    }
    let parent = dest.parent().unwrap_or(Path::new("."));
    let stem = dest.file_name()?.to_str()?;
    let mut found: Vec<PathBuf> = std::fs::read_dir(parent)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with(stem) && !n.ends_with(".part"))
                .unwrap_or(false)
        })
        .collect();
    found.sort();
    found.pop()
}

fn abr_bps(value: Option<&Value>) -> Option<i64> {
    let v = value?.as_f64()?;
    if v <= 0.0 {
        return None;
    }
    Some(if v < 2000.0 {
        (v * 1000.0) as i64
    } else {
        v as i64
    })
}

pub fn rank(track: &Track, entry: &Value) -> f64 {
    let got = entry.get("title").and_then(|v| v.as_str()).unwrap_or("");
    let got_fold = fold(got);
    let mut t = token_set_ratio(&fold(&track.title), &got_fold) / 100.0;
    if BAD_TITLE.iter().any(|b| got_fold.contains(b)) {
        t *= 0.5;
    }
    let uploader = entry.get("uploader").and_then(|v| v.as_str()).unwrap_or("");
    let channel = entry.get("channel").and_then(|v| v.as_str()).unwrap_or("");
    let a = (token_set_ratio(&fold(&track.artist), &fold(uploader)) / 100.0)
        .max(token_set_ratio(&fold(&track.artist), &fold(channel)) / 100.0)
        .max(token_set_ratio(&fold(&track.artist), &got_fold) / 100.0);
    let mut s = 0.62 * t + 0.26 * a;
    if track.duration > 0.0 {
        if let Some(duration) = entry.get("duration").and_then(|v| v.as_f64()) {
            let drift = (track.duration - duration).abs();
            s += if drift <= 2.0 {
                0.12
            } else if drift <= 6.0 {
                0.07
            } else if drift > 30.0 {
                -0.30
            } else {
                0.0
            };
        }
    }
    s.clamp(0.0, 1.0)
}

pub fn require_binary() -> Result<()> {
    let ok = std::process::Command::new("yt-dlp")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if ok {
        Ok(())
    } else {
        Err(anyhow!("yt-dlp is not installed or not on PATH"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(title: &str, uploader: &str, duration: f64) -> Value {
        serde_json::json!({"title": title, "uploader": uploader, "channel": uploader, "duration": duration})
    }

    #[test]
    fn ytdlp_ranking_fixtures() {
        let track = Track {
            title: "I won't wake up".into(),
            artist: "nos3bleed".into(),
            duration: 151.0,
            ..Default::default()
        };
        let good = entry("nos3bleed - I Won't Wake Up", "nos3bleed", 151.0);
        let album = entry("nos3bleed - FULL ALBUM playlist", "x", 3000.0);
        let wrong = entry("Some Other Song", "someone", 200.0);
        assert!(rank(&track, &good) > 0.75);
        assert!(rank(&track, &album) < rank(&track, &good));
        assert!(rank(&track, &wrong) < 0.62, "{}", rank(&track, &wrong));
    }
}
