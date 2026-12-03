//! Canonical track identity: normalization, link parsing and the Deezer
//! metadata oracle. Ported from the PoC; `fold` and the query ladder are kept
//! behaviourally identical because they decide which tracks merge.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

use crate::fuzzy::token_set_ratio;

const STOP_TOKENS: &[&str] = &[
    "feat",
    "ft",
    "featuring",
    "prod",
    "official",
    "video",
    "audio",
    "lyric",
    "lyrics",
    "hd",
    "hq",
];

/// Aggressive normalization: NFKD, strip combining marks, lowercase, drop
/// bracketed segments and marketing/feature tokens.
pub fn fold(s: &str) -> String {
    if s.is_empty() {
        return String::new();
    }
    let decomposed: String = s.nfkd().filter(|c| !is_combining_mark(*c)).collect();
    let lowered = decomposed.to_lowercase();

    let mut unbracketed = String::with_capacity(lowered.len());
    let mut depth = 0usize;
    for ch in lowered.chars() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => unbracketed.push(ch),
            _ => {}
        }
    }

    let mut cleaned = String::with_capacity(unbracketed.len());
    for ch in unbracketed.chars() {
        if ch.is_ascii_alphanumeric() {
            cleaned.push(ch);
        } else {
            cleaned.push(' ');
        }
    }

    cleaned
        .split_whitespace()
        .filter(|token| !STOP_TOKENS.contains(token))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Search-specific normalization: strip apostrophes before `fold` so a
/// contraction such as `won't` matches the `wont` used by providers.
fn fold_search(s: &str) -> String {
    let stripped: String = s.chars().filter(|c| *c != '\'' && *c != '’').collect();
    fold(&stripped)
}

/// Split user input on the common "Artist - Title" separators. With no
/// separator the whole trimmed text is the title and the artist is empty.
pub fn split_artist_title(text: &str) -> (String, String) {
    let text = text.trim();
    for sep in [" - ", " – ", " — "] {
        if let Some((artist, title)) = text.split_once(sep) {
            return (artist.trim().to_string(), title.trim().to_string());
        }
    }
    (String::new(), text.to_string())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Track {
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub duration: f64,
    #[serde(default)]
    pub isrc: String,
    #[serde(default)]
    pub track_no: Option<i32>,
    #[serde(default)]
    pub year: String,
    #[serde(default)]
    pub deezer_id: Option<i64>,
    #[serde(default)]
    pub cover: String,
    #[serde(default = "default_source")]
    pub source: String,
    #[serde(default)]
    pub aliases: Vec<String>,
}

fn default_source() -> String {
    "text".to_string()
}

impl Track {
    pub fn identity_key(&self) -> String {
        format!(
            "{}|{}|{}",
            fold(&self.title),
            fold(&self.artist),
            self.duration.round() as i64
        )
    }

    /// Search strings, cheapest and most precise first. Deliberately never
    /// includes the bare ISRC: Soulseek matches names, so an ISRC query costs
    /// a full timeout and can never hit.
    pub fn queries(&self) -> Vec<String> {
        let mut q: Vec<String> = Vec::new();
        if !self.artist.is_empty() && !self.title.is_empty() {
            q.push(format!("{} {}", self.artist, self.title));
        }
        if !self.title.is_empty() {
            q.push(self.title.clone());
        }
        if !self.album.is_empty() && !self.title.is_empty() && self.album != self.title {
            q.push(format!("{} {}", self.album, self.title));
        }
        if !self.artist.is_empty() && !self.album.is_empty() {
            q.push(format!("{} {}", self.artist, self.album));
        }
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for item in q {
            let key = item.trim().to_lowercase();
            if !key.is_empty() && seen.insert(key) {
                out.push(item.trim().to_string());
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Link parsing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedLink {
    pub kind: String,
    pub id: String,
}

fn is_alnum(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric())
}

fn trim_url_tail(s: &str) -> &str {
    s.split(['?', '#']).next().unwrap_or(s)
}

pub fn parse_link(text: &str) -> Option<ParsedLink> {
    let text = text.trim();

    if let Some(idx) = text.find("open.spotify.com/") {
        let rest = &text[idx + "open.spotify.com/".len()..];
        let mut parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
        if parts.first().is_some_and(|p| p.starts_with("intl-")) {
            parts.remove(0);
        }
        if parts.len() >= 2 {
            let kind = parts[0];
            let id = trim_url_tail(parts[1]);
            if matches!(kind, "track" | "album" | "playlist" | "artist") && is_alnum(id) {
                return Some(ParsedLink {
                    kind: format!("spotify_{kind}"),
                    id: id.to_string(),
                });
            }
        }
    }

    if let Some(idx) = text.find("deezer.com/") {
        let rest = &text[idx + "deezer.com/".len()..];
        let mut parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
        if parts
            .first()
            .is_some_and(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_alphabetic()))
        {
            parts.remove(0);
        }
        if parts.len() >= 2 {
            let kind = parts[0];
            let id = trim_url_tail(parts[1]);
            if matches!(kind, "track" | "album" | "playlist")
                && !id.is_empty()
                && id.chars().all(|c| c.is_ascii_digit())
            {
                return Some(ParsedLink {
                    kind: format!("deezer_{kind}"),
                    id: id.to_string(),
                });
            }
        }
    }

    if let Some(idx) = text.find("music.apple.com/") {
        let rest = &text[idx + "music.apple.com/".len()..];
        let mut parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
        if parts
            .first()
            .is_some_and(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_alphabetic()))
        {
            parts.remove(0);
        }
        if parts.len() >= 2 && matches!(parts[0], "album" | "playlist") {
            if let Some(query) = rest.split('?').nth(1) {
                if let Some(track) = query
                    .split('&')
                    .find_map(|kv| kv.strip_prefix("i="))
                    .filter(|v| v.chars().all(|c| c.is_ascii_digit()))
                {
                    return Some(ParsedLink {
                        kind: "apple_track".into(),
                        id: track.to_string(),
                    });
                }
            }
            if let Some(last) = parts.last() {
                let last = trim_url_tail(last);
                let digits: String = last
                    .trim_start_matches("id")
                    .chars()
                    .filter(|c| c.is_ascii_digit())
                    .collect();
                if !digits.is_empty() {
                    return Some(ParsedLink {
                        kind: "apple_album".into(),
                        id: digits,
                    });
                }
            }
        }
    }

    None
}

pub fn looks_like_isrc(text: &str) -> bool {
    let up = text.trim().to_uppercase();
    up.len() == 12
        && up.chars().take(2).all(|c| c.is_ascii_alphabetic())
        && up.chars().nth(2).is_some_and(|c| c.is_ascii_alphanumeric())
        && up
            .chars()
            .skip(2)
            .take(3)
            .all(|c| c.is_ascii_alphanumeric())
        && up.chars().skip(5).all(|c| c.is_ascii_digit())
}

// ---------------------------------------------------------------------------
// Deezer oracle
// ---------------------------------------------------------------------------

#[derive(Default, Deserialize)]
struct DeezerArtist {
    name: Option<String>,
}

#[derive(Default, Deserialize)]
struct DeezerAlbum {
    title: Option<String>,
    cover_xl: Option<String>,
    cover_big: Option<String>,
    cover_medium: Option<String>,
}

#[derive(Default, Deserialize)]
struct DeezerTrack {
    id: Option<i64>,
    title: Option<String>,
    duration: Option<f64>,
    isrc: Option<String>,
    artist: Option<DeezerArtist>,
    album: Option<DeezerAlbum>,
}

fn track_from_deezer(t: DeezerTrack, source: &str) -> Track {
    let album = t.album.unwrap_or_default();
    let cover = album
        .cover_xl
        .or(album.cover_big)
        .or(album.cover_medium)
        .unwrap_or_default();
    Track {
        title: t.title.unwrap_or_default(),
        artist: t.artist.and_then(|a| a.name).unwrap_or_default(),
        album: album.title.unwrap_or_default(),
        duration: t.duration.unwrap_or(0.0),
        isrc: t.isrc.unwrap_or_default(),
        deezer_id: t.id,
        cover,
        source: source.to_string(),
        ..Default::default()
    }
}

/// Score a candidate's title against the wanted title. The wanted title is
/// compared with both the candidate title and its "title artist" form, taking
/// the best so extra artist tokens do not penalise an otherwise exact match.
fn candidate_title_score(want_title: &str, candidate: &Track) -> f64 {
    let by_title = token_set_ratio(want_title, &fold_search(&candidate.title));
    let combined = format!("{} {}", candidate.title, candidate.artist);
    let by_combined = token_set_ratio(want_title, &fold_search(&combined));
    by_title.max(by_combined)
}

/// Rank raw Deezer search results without touching the network so the
/// matching rules can be unit tested. When no artist is supplied only the
/// title similarity contributes; otherwise title dominates at 60 %.
fn rank_candidates(
    want_title: &str,
    want_artist: &str,
    items: Vec<serde_json::Value>,
    limit: usize,
) -> Vec<Track> {
    let want_t = fold_search(want_title);
    let want_a = fold_search(want_artist);
    let mut ranked: Vec<(f64, Track)> = Vec::new();
    for item in items.into_iter().take(limit.saturating_mul(3)) {
        let Ok(t) = serde_json::from_value::<DeezerTrack>(item) else {
            continue;
        };
        let tr = track_from_deezer(t, "deezer");
        let s_t = candidate_title_score(&want_t, &tr);
        let score = if want_a.is_empty() {
            s_t
        } else {
            0.6 * s_t + 0.4 * token_set_ratio(&want_a, &fold_search(&tr.artist))
        };
        ranked.push((score, tr));
    }
    ranked.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    ranked
        .into_iter()
        .take(limit)
        .filter(|(score, _)| *score > 50.0)
        .map(|(_, t)| t)
        .collect()
}

const DEFAULT_CACHE_TTL: Duration = Duration::from_secs(300);
const CACHE_PRUNE_AT: usize = 512;

#[derive(Clone)]
struct CacheEntry {
    value: serde_json::Value,
    expires_at: Instant,
}

#[derive(Clone)]
pub struct DeezerOracle {
    base: String,
    contact: String,
    cache: Arc<Mutex<HashMap<String, CacheEntry>>>,
    ttl: Duration,
}

impl DeezerOracle {
    pub fn new(base: impl Into<String>, contact: impl Into<String>) -> Self {
        Self::with_ttl(base, contact, DEFAULT_CACHE_TTL)
    }

    pub fn with_ttl(base: impl Into<String>, contact: impl Into<String>, ttl: Duration) -> Self {
        Self {
            base: base.into().trim_end_matches('/').to_string(),
            contact: contact.into(),
            cache: Arc::new(Mutex::new(HashMap::new())),
            ttl: ttl.max(Duration::from_secs(1)),
        }
    }

    async fn get(
        &self,
        http: &Client,
        path: &str,
        params: &[(&str, String)],
    ) -> Result<serde_json::Value> {
        let key = format!("{path}?{params:?}");
        {
            let mut cache = self.cache.lock().await;
            if let Some(entry) = cache.get(&key) {
                if entry.expires_at > Instant::now() {
                    return Ok(entry.value.clone());
                }
                cache.remove(&key);
            }
        }
        let mut last_err = anyhow!("deezer request failed");
        for attempt in 0..3u32 {
            let resp = http
                .get(format!("{}{path}", self.base))
                .query(params)
                .header(reqwest::header::USER_AGENT, &self.contact)
                .timeout(std::time::Duration::from_secs(20))
                .send()
                .await;
            match resp {
                Ok(r) => {
                    let status = r.status();
                    if status.is_success() {
                        let value: serde_json::Value = r.json().await?;
                        if value.get("error").is_some() {
                            return Err(anyhow!("deezer: {value}"));
                        }
                        let now = Instant::now();
                        let mut cache = self.cache.lock().await;
                        if cache.len() >= CACHE_PRUNE_AT {
                            cache.retain(|_, entry| entry.expires_at > now);
                        }
                        cache.insert(
                            key.clone(),
                            CacheEntry {
                                value: value.clone(),
                                expires_at: now + self.ttl,
                            },
                        );
                        return Ok(value);
                    }
                    if matches!(status.as_u16(), 429 | 500 | 502 | 503) {
                        tokio::time::sleep(std::time::Duration::from_millis(
                            1500 * (attempt as u64 + 1),
                        ))
                        .await;
                        last_err = anyhow!("deezer HTTP {status}");
                        continue;
                    }
                    return Err(anyhow!("deezer HTTP {status} for {path}"));
                }
                Err(e) => {
                    last_err = e.into();
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                }
            }
        }
        Err(last_err)
    }

    /// Search Deezer and propagate provider failures so the API can tell the
    /// difference between "no matches" and "the catalog is unavailable".
    pub async fn search_checked(
        &self,
        http: &Client,
        title: &str,
        artist: &str,
        limit: usize,
    ) -> Result<Vec<Track>> {
        let q = format!("{artist} {title}").trim().to_string();
        let value = self
            .get(
                http,
                "/search",
                &[("q", q), ("limit", (limit * 2).to_string())],
            )
            .await?;
        let items = value
            .get("data")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        Ok(rank_candidates(title, artist, items, limit))
    }

    /// Best-effort variant used by acquisition and imports, where a temporary
    /// metadata outage should degrade to the caller's own identity fallback.
    pub async fn search(
        &self,
        http: &Client,
        title: &str,
        artist: &str,
        limit: usize,
    ) -> Vec<Track> {
        match self.search_checked(http, title, artist, limit).await {
            Ok(tracks) => tracks,
            Err(error) => {
                tracing::warn!(error = %error, "deezer search failed");
                Vec::new()
            }
        }
    }

    pub async fn by_isrc(&self, http: &Client, isrc: &str) -> Result<Option<Track>> {
        let value = self.get(http, &format!("/track/isrc:{isrc}"), &[]).await?;
        if value.get("id").and_then(|v| v.as_i64()).is_none() {
            return Ok(None);
        }
        let t: DeezerTrack = serde_json::from_value(value)?;
        Ok(Some(track_from_deezer(t, "isrc")))
    }

    pub async fn link(&self, http: &Client, kind: &str, id: &str) -> Result<Vec<Track>> {
        match kind {
            "deezer_track" => {
                let value = self.get(http, &format!("/track/{id}"), &[]).await?;
                Ok(vec![track_from_deezer(
                    serde_json::from_value(value)?,
                    "link",
                )])
            }
            "deezer_album" => {
                let value = self.get(http, &format!("/album/{id}"), &[]).await?;
                Ok(value
                    .get("tracks")
                    .and_then(|v| v.get("data"))
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|v| serde_json::from_value::<DeezerTrack>(v).ok())
                    .map(|t| track_from_deezer(t, "link"))
                    .collect())
            }
            "deezer_playlist" => {
                let value = self.get(http, &format!("/playlist/{id}"), &[]).await?;
                Ok(value
                    .get("tracks")
                    .and_then(|v| v.get("data"))
                    .and_then(|v| v.as_array())
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|v| serde_json::from_value::<DeezerTrack>(v).ok())
                    .map(|t| track_from_deezer(t, "link"))
                    .collect())
            }
            "spotify_track" => Ok(self.spotify_meta(http, id, false).await),
            "spotify_album" => Ok(self.spotify_meta(http, id, true).await),
            "apple_track" | "apple_album" => self.apple_via_itunes(http, id).await,
            _ => Ok(Vec::new()),
        }
    }

    // -- Spotify public embed metadata -------------------------------------
    const SPOTIFY_UA: &'static str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 \
        (KHTML, like Gecko) Chrome/124.0 Safari/537.36";

    async fn spotify_embed_meta(
        &self,
        http: &Client,
        kind: &str,
        id: &str,
    ) -> Option<serde_json::Value> {
        let url = format!("https://open.spotify.com/embed/{kind}/{id}");
        let resp = http
            .get(url)
            .header(reqwest::header::USER_AGENT, Self::SPOTIFY_UA)
            .timeout(std::time::Duration::from_secs(20))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let text = resp.text().await.ok()?;
        let mut rest = text.as_str();
        while let Some(start) = rest.find("<script") {
            let after = &rest[start..];
            let tag_end = after.find('>')?;
            let tag = &after[..tag_end];
            if !tag.contains("application/json") {
                rest = &after[tag_end + 1..];
                continue;
            }
            let body_start = &after[tag_end + 1..];
            let end = body_start.find("</script>")?;
            let body = &body_start[..end];
            if let Ok(payload) = serde_json::from_str::<serde_json::Value>(body) {
                if let Some(entity) = payload
                    .get("props")
                    .and_then(|v| v.get("pageProps"))
                    .and_then(|v| v.get("state"))
                    .and_then(|v| v.get("data"))
                    .and_then(|v| v.get("entity"))
                {
                    if matches!(
                        entity.get("type").and_then(|v| v.as_str()),
                        Some("track") | Some("album")
                    ) {
                        return Some(entity.clone());
                    }
                }
            }
            rest = &body_start[end + "</script>".len()..];
        }
        None
    }

    async fn spotify_meta(&self, http: &Client, id: &str, album: bool) -> Vec<Track> {
        let kind = if album { "album" } else { "track" };
        let Some(entity) = self.spotify_embed_meta(http, kind, id).await else {
            return Vec::new();
        };
        let title = entity
            .get("name")
            .or_else(|| entity.get("title"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if title.is_empty() {
            return Vec::new();
        }
        let artists: Vec<String> = entity
            .get("artists")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|a| a.get("name").and_then(|v| v.as_str()).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let duration = entity
            .get("duration")
            .and_then(|v| v.as_f64())
            .map(|ms| ms / 1000.0)
            .unwrap_or(0.0);
        let cover = entity
            .get("visualIdentity")
            .and_then(|v| v.get("image"))
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.last())
            .and_then(|i| i.get("url"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let year = entity
            .get("releaseDate")
            .and_then(|v| v.get("isoString"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .chars()
            .take(4)
            .collect::<String>();

        if album {
            if let Some(list) = entity.get("trackList").and_then(|v| v.as_array()) {
                if !list.is_empty() {
                    return list
                        .iter()
                        .filter_map(|item| {
                            let title = item.get("title").and_then(|v| v.as_str())?.to_string();
                            let album_title = title_from_entity(&entity, &title);
                            Some(Track {
                                title,
                                artist: artists.first().cloned().unwrap_or_default(),
                                album: album_title,
                                duration: item
                                    .get("duration")
                                    .and_then(|v| v.as_f64())
                                    .map(|ms| ms / 1000.0)
                                    .unwrap_or(0.0),
                                year: year.clone(),
                                cover: cover.clone(),
                                source: "spotify_album".into(),
                                ..Default::default()
                            })
                        })
                        .collect();
                }
            }
        }

        let mut searches: Vec<(String, String)> = Vec::new();
        if let Some(primary) = artists.first() {
            searches.push((title.clone(), primary.clone()));
            if artists.len() > 1 {
                searches.push((title.clone(), artists.join(" ")));
            }
        }
        searches.push((title.clone(), String::new()));

        let mut candidates: Vec<Track> = Vec::new();
        for (t, a) in &searches {
            candidates = self.search(http, t, a, 8).await;
            if !candidates.is_empty() {
                break;
            }
        }

        if duration > 0.0 {
            let mut close: Vec<Track> = candidates
                .iter()
                .filter(|c| c.duration > 0.0 && (c.duration - duration).abs() <= 6.0)
                .cloned()
                .collect();
            if !close.is_empty() {
                close.sort_by(|a, b| {
                    (a.duration - duration)
                        .abs()
                        .partial_cmp(&(b.duration - duration).abs())
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
                let mut best = close.remove(0);
                if best.cover.is_empty() {
                    best.cover = cover.clone();
                }
                if best.year.is_empty() {
                    best.year = year.clone();
                }
                let mut out = vec![best];
                out.extend(close.into_iter().take(2));
                return out;
            }
        } else if let Some(best) = candidates.into_iter().next() {
            let mut best = best;
            if best.cover.is_empty() {
                best.cover = cover.clone();
            }
            return vec![best];
        }

        // No confident Deezer match: keep the real Spotify identity rather than
        // filing a different song.
        vec![Track {
            title: title.clone(),
            artist: artists.first().cloned().unwrap_or_default(),
            duration,
            year,
            cover,
            source: "spotify_embed".into(),
            ..Default::default()
        }]
    }

    async fn apple_via_itunes(&self, http: &Client, id: &str) -> Result<Vec<Track>> {
        let resp = http
            .get("https://itunes.apple.com/lookup")
            .query(&[("id", id)])
            .timeout(std::time::Duration::from_secs(20))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Ok(Vec::new());
        }
        let value: serde_json::Value = resp.json().await?;
        for item in value
            .get("results")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
        {
            let wrapper = item
                .get("wrapperType")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if wrapper == "track" || wrapper == "song" {
                let cover = item
                    .get("artworkUrl100")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .replace("100x100", "600x600");
                return Ok(vec![Track {
                    title: item
                        .get("trackName")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    artist: item
                        .get("artistName")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    album: item
                        .get("collectionName")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    duration: item
                        .get("trackTimeMillis")
                        .and_then(|v| v.as_f64())
                        .map(|ms| ms / 1000.0)
                        .unwrap_or(0.0),
                    year: item
                        .get("releaseDate")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .chars()
                        .take(4)
                        .collect(),
                    cover,
                    source: "apple".into(),
                    ..Default::default()
                }]);
            }
        }
        Ok(Vec::new())
    }
}

fn title_from_entity(entity: &serde_json::Value, fallback: &str) -> String {
    entity
        .get("name")
        .or_else(|| entity.get("title"))
        .and_then(|v| v.as_str())
        .unwrap_or(fallback)
        .to_string()
}

/// Resolve arbitrary input ("Artist - Title", a link, an ISRC, or a bare
/// title) to canonical tracks, best match first.
pub async fn resolve(http: &Client, oracle: &DeezerOracle, text: &str) -> Result<Vec<Track>> {
    let text = text.trim();
    if text.is_empty() {
        return Err(anyhow!("empty query"));
    }

    if let Some(link) = parse_link(text) {
        let tracks = oracle.link(http, &link.kind, &link.id).await?;
        if tracks.is_empty() {
            return Err(anyhow!("could not expand link {text}"));
        }
        return Ok(tracks);
    }

    if looks_like_isrc(text) {
        let isrc = text.to_uppercase();
        return match oracle.by_isrc(http, &isrc).await? {
            Some(t) => Ok(vec![t]),
            None => Err(anyhow!("ISRC {isrc} not found on Deezer")),
        };
    }

    let (artist, title) = split_artist_title(text);

    if !artist.is_empty() {
        let candidates = oracle.search(http, &title, &artist, 8).await;
        if !candidates.is_empty() {
            return Ok(candidates.into_iter().take(3).collect());
        }
    }
    let candidates = oracle.search(http, &title, "", 8).await;
    if candidates.is_empty() {
        return Err(anyhow!("no canonical identity for {text:?}"));
    }
    Ok(candidates.into_iter().take(3).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fold_behaviour_matches_poc() {
        assert_eq!(fold("Völkerball"), "volkerball");
        assert_eq!(fold("Song (Remastered 2011)"), "song");
        assert_eq!(fold("Artist feat. Other"), "artist other");
        assert_eq!(fold("Track [Live]"), "track");
        assert_eq!(fold("A  B!!!"), "a b");
        assert_eq!(fold(""), "");
        assert_eq!(fold("Official HD Video"), "");
        assert_eq!(fold("Nos3bleed"), "nos3bleed");
    }

    #[test]
    fn split_artist_title_handles_common_separators() {
        assert_eq!(
            split_artist_title("pooterdabooter - she won't talk to me"),
            ("pooterdabooter".into(), "she won't talk to me".into())
        );
        assert_eq!(
            split_artist_title("Artist – Title"),
            ("Artist".into(), "Title".into())
        );
        assert_eq!(
            split_artist_title("Artist — Title"),
            ("Artist".into(), "Title".into())
        );
        assert_eq!(
            split_artist_title("  Just a title  "),
            (String::new(), "Just a title".into())
        );
    }

    #[test]
    fn deezer_ranking_prefers_the_exact_track() {
        let items = vec![
            serde_json::json!({
                "id": 3656326632i64,
                "title": "she wont talk to me",
                "artist": { "name": "pooterdabooter" }
            }),
            serde_json::json!({
                "id": 1,
                "title": "a different song",
                "artist": { "name": "someone else" }
            }),
            serde_json::json!({
                "id": 2,
                "title": "unrelated track",
                "artist": { "name": "another artist" }
            }),
        ];
        let ranked = rank_candidates("she won't talk to me", "pooterdabooter", items.clone(), 5);
        assert_eq!(ranked.first().and_then(|t| t.deezer_id), Some(3656326632));
        let ranked_no_artist = rank_candidates("she won't talk to me", "", items, 5);
        assert_eq!(
            ranked_no_artist.first().and_then(|t| t.deezer_id),
            Some(3656326632)
        );
    }

    #[test]
    fn query_ladder_never_uses_isrc() {
        let t = Track {
            title: "Schwarz".into(),
            artist: "Stahlmann".into(),
            album: "Adamant".into(),
            duration: 190.0,
            isrc: "DEU601304617".into(),
            ..Default::default()
        };
        let qs = t.queries();
        assert_eq!(qs[0], "Stahlmann Schwarz");
        assert!(!qs.contains(&"DEU601304617".to_string()));
        assert!(qs.contains(&"Stahlmann Adamant".to_string()));
        let mut dedup = qs.clone();
        dedup.sort();
        dedup.dedup();
        assert_eq!(dedup.len(), qs.len());
    }

    #[test]
    fn parse_links() {
        assert_eq!(
            parse_link("https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT"),
            Some(ParsedLink {
                kind: "spotify_track".into(),
                id: "4cOdK2wGLETKBW3PvgPWqT".into()
            })
        );
        assert_eq!(
            parse_link("https://open.spotify.com/intl-de/track/abc123"),
            Some(ParsedLink {
                kind: "spotify_track".into(),
                id: "abc123".into()
            })
        );
        assert_eq!(
            parse_link("https://www.deezer.com/track/90598833"),
            Some(ParsedLink {
                kind: "deezer_track".into(),
                id: "90598833".into()
            })
        );
        assert_eq!(
            parse_link("https://music.apple.com/us/album/x/1234?i=5678"),
            Some(ParsedLink {
                kind: "apple_track".into(),
                id: "5678".into()
            })
        );
        assert_eq!(parse_link("Stahlmann - Schwarz"), None);
    }

    #[test]
    fn isrc_detection() {
        assert!(looks_like_isrc("DEU601304617"));
        assert!(!looks_like_isrc("DEU60130461"));
        assert!(!looks_like_isrc("not-an-isrc"));
    }
}
