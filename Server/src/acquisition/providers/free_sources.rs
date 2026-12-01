//! Legally clean bonus sources: Jamendo and Internet Archive.
//!
//! Coverage for commercial catalogue is near zero. Selection is verified
//! (title/creator/duration scored), never positional.

use std::path::Path;

use anyhow::{Context, Result};
use futures_util::StreamExt;
use reqwest::Client;
use serde_json::Value;
use tokio::io::AsyncWriteExt;

use crate::acquisition::identity::Track;
use crate::acquisition::providers::ProviderResult;
use crate::acquisition::scoring::name_match;

async fn download_to(http: &Client, url: &str, dest: &Path, max_bytes: u64) -> Result<u64> {
    let resp = http
        .get(url)
        .timeout(std::time::Duration::from_secs(300))
        .send()
        .await?;
    if !resp.status().is_success() {
        anyhow::bail!("download HTTP {}", resp.status());
    }
    if let Some(len) = resp.content_length() {
        if len > max_bytes {
            anyhow::bail!("download too large ({len} bytes)");
        }
    }
    let mut file = tokio::fs::File::create(dest).await?;
    let mut stream = resp.bytes_stream();
    let mut written = 0u64;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        written += chunk.len() as u64;
        if written > max_bytes {
            anyhow::bail!("download exceeded size limit");
        }
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    Ok(written)
}

pub struct Jamendo<'a> {
    pub client_id: &'a str,
}

impl Jamendo<'_> {
    pub async fn fetch(
        &self,
        http: &Client,
        track: &Track,
        dest: &Path,
    ) -> Result<Option<ProviderResult>> {
        if self.client_id.is_empty() {
            return Ok(None);
        }
        let resp = http
            .get("https://api.jamendo.com/v3.0/tracks/")
            .query(&[
                ("client_id", self.client_id.to_string()),
                ("format", "json".into()),
                ("limit", "10".into()),
                ("search", format!("{} {}", track.artist, track.title)),
                ("audioformat", "flac".into()),
                ("include", "musicinfo".into()),
            ])
            .timeout(std::time::Duration::from_secs(25))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Ok(None);
        }
        let value: Value = resp.json().await.unwrap_or(Value::Null);
        let results = value
            .get("results")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let mut best: Option<(f64, Value)> = None;
        for item in results {
            let t_s = name_match(
                &track.title,
                item.get("name").and_then(|v| v.as_str()).unwrap_or(""),
            );
            let a_s = name_match(
                &track.artist,
                item.get("artist_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or(""),
            );
            let mut score = 0.65 * t_s + 0.25 * a_s;
            if track.duration > 0.0 {
                if let Some(d) = item.get("duration").and_then(|v| v.as_f64()) {
                    let drift = (d - track.duration).abs();
                    score += if drift <= 3.0 {
                        0.10
                    } else if drift <= 8.0 {
                        0.05
                    } else {
                        -0.25
                    };
                }
            }
            if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
                best = Some((score, item));
            }
        }
        let Some((score, item)) = best else {
            return Ok(None);
        };
        if score < 0.68 {
            return Ok(None);
        }
        let Some(url) = item
            .get("audiodownload")
            .or_else(|| item.get("audio"))
            .and_then(|v| v.as_str())
        else {
            return Ok(None);
        };
        download_to(http, url, dest, 500 * 1024 * 1024)
            .await
            .context("jamendo download")?;
        Ok(Some(
            ProviderResult::new(dest.to_path_buf(), true, "jamendo", score).with_detail(
                serde_json::json!({
                    "license": "CC",
                    "url": url,
                    "title": item.get("name"),
                }),
            ),
        ))
    }
}

pub struct InternetArchive;

fn escape(s: &str) -> String {
    s.replace('"', "").replace(':', " ")
}

impl InternetArchive {
    pub async fn fetch(
        &self,
        http: &Client,
        track: &Track,
        dest: &Path,
    ) -> Result<Option<ProviderResult>> {
        let query = format!(
            "format:(FLAC) AND (title:(\"{}\") OR creator:(\"{}\"))",
            escape(&track.title),
            escape(&track.artist)
        );
        let resp = http
            .get("https://archive.org/advancedsearch.php")
            .query(&[
                ("q", query),
                ("fl[]", "identifier".to_string()),
                ("fl[]", "title".to_string()),
                ("fl[]", "creator".to_string()),
                ("rows", "8".to_string()),
                ("output", "json".to_string()),
            ])
            .timeout(std::time::Duration::from_secs(30))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Ok(None);
        }
        let value: Value = resp.json().await.unwrap_or(Value::Null);
        let docs = value
            .get("response")
            .and_then(|v| v.get("docs"))
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();

        let mut best: Option<(f64, String, String, String)> = None;
        for doc in docs {
            let Some(ident) = doc.get("identifier").and_then(|v| v.as_str()) else {
                continue;
            };
            let meta = http
                .get(format!("https://archive.org/metadata/{ident}"))
                .timeout(std::time::Duration::from_secs(30))
                .send()
                .await;
            let meta = match meta {
                Ok(r) if r.status().is_success() => r.json::<Value>().await.unwrap_or(Value::Null),
                _ => continue,
            };
            let metadata = meta.get("metadata").cloned().unwrap_or(Value::Null);
            let item_title = metadata
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let creator = match metadata.get("creator") {
                Some(Value::Array(arr)) => arr
                    .iter()
                    .filter_map(|v| v.as_str())
                    .collect::<Vec<_>>()
                    .join(", "),
                Some(Value::String(s)) => s.clone(),
                _ => String::new(),
            };
            let item_score =
                name_match(&track.title, &item_title).max(name_match(&track.artist, &item_title));
            let creator_score = name_match(&track.artist, &creator);
            if item_score.max(creator_score) < 0.55 {
                continue;
            }
            for file in meta
                .get("files")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default()
            {
                let name = file.get("name").and_then(|v| v.as_str()).unwrap_or("");
                if !name.to_lowercase().ends_with(".flac") {
                    continue;
                }
                let base = name.rsplit('/').next().unwrap_or(name);
                let file_title_score = name_match(&track.title, base);
                let mut score = file_title_score.max(item_score) * 0.6
                    + creator_score * 0.25
                    + 0.1 * item_score.min(creator_score);
                if track.duration > 0.0 {
                    let secs = file
                        .get("length")
                        .and_then(|v| v.as_str())
                        .and_then(|v| v.parse::<f64>().ok())
                        .or_else(|| file.get("length").and_then(|v| v.as_f64()))
                        .unwrap_or(0.0);
                    if secs > 0.0 {
                        let drift = (secs - track.duration).abs();
                        if drift <= 4.0 {
                            score += 0.15;
                        } else if drift > 25.0 {
                            score -= 0.35;
                        }
                    }
                }
                if best.as_ref().map(|(s, _, _, _)| score > *s).unwrap_or(true) {
                    best = Some((
                        score,
                        ident.to_string(),
                        name.to_string(),
                        format!("https://archive.org/download/{ident}/{name}"),
                    ));
                }
            }
        }

        let Some((score, ident, name, url)) = best else {
            return Ok(None);
        };
        if score < 0.70 {
            return Ok(None);
        }
        download_to(http, &url, dest, 2 * 1024 * 1024 * 1024)
            .await
            .context("archive download")?;
        Ok(Some(
            ProviderResult::new(dest.to_path_buf(), true, "archive.org", score)
                .with_detail(serde_json::json!({"identifier": ident, "file": name, "url": url})),
        ))
    }
}
