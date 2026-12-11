//! Lyrics lookup, caching and background fetch jobs.
//!
//! Provider order is deliberate: an embedded synced LRC tag or an LRCLIB
//! synced result wins over everything else, then embedded plain tags, then
//! plain LRCLIB, and finally lyrics.ovh. A row in `track_lyrics` is the
//! durable answer for a track, including the negative `missing` result, so
//! automatic enqueues stop after the first stored answer.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::process::Command;
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;
use uuid::Uuid;

use crate::auth::extractors::{AdminUser, AuthUser};
use crate::error::{ApiResult, AppError};
use crate::fuzzy::{partial_ratio, token_set_ratio};
use crate::jobs::kinds::JobKind;
use crate::jobs::queue::{self, JobRow};
use crate::state::AppState;

const LRCLIB_BASE: &str = "https://lrclib.net";
const LYRICS_OVH_BASE: &str = "https://api.lyrics.ovh/v1";
const PROVIDER_TIMEOUT: Duration = Duration::from_secs(20);
/// LRCLIB asks clients to stay around one request per second. The gate is
/// process-wide: per-job delays are not enough when several workers start at
/// once (startup backfill), which caused a 429 stampede.
const LRCLIB_INTERVAL: Duration = Duration::from_millis(1100);

struct LrclibGate {
    last_request: Instant,
    blocked_until: Instant,
}

fn lrclib_gate() -> &'static tokio::sync::Mutex<LrclibGate> {
    static GATE: OnceLock<tokio::sync::Mutex<LrclibGate>> = OnceLock::new();
    GATE.get_or_init(|| {
        let now = Instant::now();
        tokio::sync::Mutex::new(LrclibGate {
            last_request: now,
            blocked_until: now,
        })
    })
}

async fn pace_lrclib() {
    let mut gate = lrclib_gate().lock().await;
    let earliest = (gate.last_request + LRCLIB_INTERVAL).max(gate.blocked_until);
    let wait = earliest.saturating_duration_since(Instant::now());
    if !wait.is_zero() {
        tokio::time::sleep(wait).await;
    }
    gate.last_request = Instant::now();
}

async fn note_lrclib_rate_limit(wait: Duration) {
    let mut gate = lrclib_gate().lock().await;
    gate.blocked_until = Instant::now() + wait;
}

fn retry_after(response: &reqwest::Response) -> Duration {
    response
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(|seconds| Duration::from_secs(seconds.clamp(1, 120)))
        .unwrap_or_else(|| Duration::from_secs(10))
}

/// Keep at most this many lyrics jobs active per process. The HTTP gate still
/// serializes LRCLIB calls; this just avoids dozens of idle DB connections.
fn lyrics_job_gate() -> &'static tokio::sync::Semaphore {
    static GATE: OnceLock<tokio::sync::Semaphore> = OnceLock::new();
    GATE.get_or_init(|| tokio::sync::Semaphore::new(2))
}

// ---------------------------------------------------------------------------
// HTTP responses and routes
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct LyricsResponse {
    pub track_id: Uuid,
    pub status: String,
    pub synced: bool,
    pub provider: Option<String>,
    pub lrc: Option<String>,
    pub plain: Option<String>,
    pub score: Option<f32>,
    pub fetched_at: Option<DateTime<Utc>>,
    pub job_id: Option<Uuid>,
}

impl LyricsResponse {
    fn queued(track_id: Uuid, job_id: Option<Uuid>) -> Self {
        Self {
            track_id,
            status: "queued".to_string(),
            synced: false,
            provider: None,
            lrc: None,
            plain: None,
            score: None,
            fetched_at: None,
            job_id,
        }
    }
}

impl From<LyricsRow> for LyricsResponse {
    fn from(row: LyricsRow) -> Self {
        Self {
            track_id: row.track_id,
            status: row.status,
            synced: row.synced,
            provider: Some(row.provider),
            lrc: row.lrc,
            plain: row.plain,
            score: row.score,
            fetched_at: Some(row.fetched_at),
            job_id: None,
        }
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
struct LyricsRow {
    track_id: Uuid,
    status: String,
    synced: bool,
    provider: String,
    lrc: Option<String>,
    plain: Option<String>,
    score: Option<f32>,
    fetched_at: DateTime<Utc>,
}

pub async fn get_track_lyrics(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(track_id): Path<Uuid>,
) -> ApiResult<Json<LyricsResponse>> {
    ensure_track_exists(&state, track_id).await?;
    if let Some(row) = fetch_row(&state.db, track_id).await? {
        return Ok(Json(row.into()));
    }

    let job_id = enqueue_for_track(&state, track_id, false).await?;
    if job_id.is_none() {
        // Another request may have stored a result between the read and the
        // enqueue. Prefer that durable answer over a misleading `queued`.
        if let Some(row) = fetch_row(&state.db, track_id).await? {
            return Ok(Json(row.into()));
        }
    }
    Ok(Json(LyricsResponse::queued(track_id, job_id)))
}

pub async fn refresh_track_lyrics(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(track_id): Path<Uuid>,
) -> ApiResult<Json<LyricsResponse>> {
    ensure_track_exists(&state, track_id).await?;
    let job_id = enqueue_for_track(&state, track_id, true).await?;
    Ok(Json(LyricsResponse::queued(track_id, job_id)))
}

#[derive(Debug, Default, Deserialize)]
pub struct BackfillRequest {
    pub limit: Option<i64>,
}

pub async fn admin_backfill_lyrics(
    State(state): State<AppState>,
    _admin: AdminUser,
    body: Bytes,
) -> ApiResult<Json<Value>> {
    let limit = if body.is_empty() {
        200
    } else {
        serde_json::from_slice::<BackfillRequest>(&body)
            .map_err(crate::error::json_body_error)?
            .limit
            .unwrap_or(200)
    };
    let queued = backfill(&state, limit.clamp(1, 500)).await?;
    Ok(Json(json!({ "queued": queued })))
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/tracks/{track_id}/lyrics", get(get_track_lyrics))
        .route(
            "/tracks/{track_id}/lyrics/refresh",
            post(refresh_track_lyrics),
        )
        .route("/admin/lyrics/backfill", post(admin_backfill_lyrics))
}

async fn ensure_track_exists(state: &AppState, track_id: Uuid) -> ApiResult<()> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tracks WHERE id = $1)")
        .bind(track_id)
        .fetch_one(&state.db)
        .await?;
    if !exists {
        return Err(AppError::not_found("track_not_found", "Track not found"));
    }
    Ok(())
}

async fn fetch_row(db: &sqlx::PgPool, track_id: Uuid) -> Result<Option<LyricsRow>, AppError> {
    Ok(sqlx::query_as::<_, LyricsRow>(
        "SELECT track_id, status, synced, provider, lrc, plain, score, fetched_at
         FROM track_lyrics WHERE track_id = $1",
    )
    .bind(track_id)
    .fetch_optional(db)
    .await?)
}

// ---------------------------------------------------------------------------
// Enqueueing and backfill
// ---------------------------------------------------------------------------

/// Enqueue one `fetch_lyrics` job for `track_id`.
///
/// The advisory lock serializes the check-then-insert across processes. The
/// return value is the active job id (newly inserted or already queued), or
/// `None` when a non-forced call finds a durable `track_lyrics` row.
pub async fn enqueue_for_track(
    state: &AppState,
    track_id: Uuid,
    force: bool,
) -> Result<Option<Uuid>, AppError> {
    let key = track_id.to_string();
    let mut tx = state.db.begin().await?;

    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('lyrics:' || $1, 0))")
        .bind(&key)
        .execute(&mut *tx)
        .await?;

    let existing: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM jobs
         WHERE kind = $1 AND status IN ('queued', 'running')
           AND payload->>'track_id' = $2
         LIMIT 1",
    )
    .bind(JobKind::FetchLyrics.as_str())
    .bind(&key)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(id) = existing {
        if force {
            // A manual refresh must not be swallowed by an already queued
            // non-forced job.
            sqlx::query(
                "UPDATE jobs SET payload = payload || jsonb_build_object('force', true),
                                  updated_at = now()
                 WHERE id = $1 AND status = 'queued'",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        return Ok(Some(id));
    }

    if !force {
        let has_row: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM track_lyrics WHERE track_id = $1)")
                .bind(track_id)
                .fetch_one(&mut *tx)
                .await?;
        if has_row {
            tx.rollback().await?;
            return Ok(None);
        }
    }

    let payload = if force {
        json!({ "track_id": track_id, "force": true })
    } else {
        json!({ "track_id": track_id })
    };
    let id = queue::enqueue_tx(&mut tx, JobKind::FetchLyrics, None, payload, None).await?;
    tx.commit().await?;
    Ok(Some(id))
}

/// Queue lyrics for ready library audio that has no lyrics row and no active
/// lyrics job. Returns the number of tracks for which a job is active after
/// the call (newly inserted, or a concurrent request won the race).
pub async fn backfill(state: &AppState, limit: i64) -> Result<i64, AppError> {
    let limit = limit.clamp(1, 500);
    let track_ids: Vec<Uuid> = sqlx::query_scalar(
        r#"
        SELECT t.id
        FROM tracks t
        WHERE EXISTS (
            SELECT 1 FROM audio_files af
            WHERE af.track_id = t.id AND af.status = 'ready' AND af.scope = 'library'
        )
          AND NOT EXISTS (SELECT 1 FROM track_lyrics tl WHERE tl.track_id = t.id)
          AND NOT EXISTS (
              SELECT 1 FROM jobs j
              WHERE j.kind = $1 AND j.status IN ('queued', 'running')
                AND j.payload->>'track_id' = t.id::text
          )
        ORDER BY t.created_at ASC, t.id ASC
        LIMIT $2
        "#,
    )
    .bind(JobKind::FetchLyrics.as_str())
    .bind(limit)
    .fetch_all(&state.db)
    .await?;

    let mut queued = 0i64;
    for track_id in track_ids {
        if enqueue_for_track(state, track_id, false).await?.is_some() {
            queued += 1;
        }
    }
    Ok(queued)
}

// ---------------------------------------------------------------------------
// Worker entry point
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, sqlx::FromRow)]
struct TrackMetaRow {
    title: String,
    artist: Option<String>,
    album: Option<String>,
    duration_ms: Option<i32>,
}

#[derive(Debug, Clone)]
struct TrackMeta {
    title: String,
    artist: Option<String>,
    album: Option<String>,
    duration_ms: Option<i32>,
}

pub async fn run_fetch(state: &AppState, job: &JobRow) -> Result<Value> {
    let _permit = lyrics_job_gate()
        .acquire()
        .await
        .map_err(|_| anyhow!("lyrics job gate closed"))?;
    let track_id: Uuid = job
        .payload
        .get("track_id")
        .and_then(|v| v.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| anyhow!("fetch_lyrics job is missing track_id"))?;
    let force = job
        .payload
        .get("force")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    tracing::debug!(%track_id, force, "fetching lyrics");

    let meta = load_track_meta(&state.db, track_id)
        .await?
        .ok_or_else(|| anyhow!("track {track_id} no longer exists"))?;

    let mut candidates = Vec::new();
    if let Some(candidate) = embedded_candidate(state, track_id).await {
        candidates.push(candidate);
    }

    match lrclib_candidates(state, &meta).await {
        Ok(mut found) => candidates.append(&mut found),
        Err(error) => {
            if candidates.is_empty() {
                return Err(error);
            }
            tracing::warn!(%track_id, error = %error, "LRCLIB lookup failed; using local lyrics");
        }
    }

    if choose_best(&candidates).is_none() {
        match lyrics_ovh_candidate(state, &meta).await {
            Ok(Some(candidate)) => candidates.push(candidate),
            Ok(None) => {}
            Err(error) => {
                if candidates.is_empty() {
                    return Err(error);
                }
                tracing::warn!(%track_id, error = %error, "lyrics.ovh lookup failed");
            }
        }
    }

    let stored = match choose_best(&candidates) {
        Some(candidate) => stored_from_candidate(track_id, candidate),
        None => StoredLyrics::missing(track_id),
    };
    upsert_lyrics(&state.db, &stored).await?;

    Ok(json!({
        "status": stored.status,
        "track_id": track_id,
        "provider": stored.provider,
        "synced": stored.synced,
        "score": stored.score,
    }))
}

async fn load_track_meta(db: &sqlx::PgPool, track_id: Uuid) -> Result<Option<TrackMeta>> {
    let row = sqlx::query_as::<_, TrackMetaRow>(
        r#"
        SELECT t.title, ar.name AS artist, al.title AS album, t.duration_ms
        FROM tracks t
        LEFT JOIN artists ar ON ar.id = t.primary_artist_id
        LEFT JOIN albums al ON al.id = t.album_id
        WHERE t.id = $1
        "#,
    )
    .bind(track_id)
    .fetch_optional(db)
    .await?;
    Ok(row.map(|row| TrackMeta {
        title: row.title,
        artist: row.artist,
        album: row.album,
        duration_ms: row.duration_ms,
    }))
}

// ---------------------------------------------------------------------------
// Stored result
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct StoredLyrics {
    track_id: Uuid,
    status: &'static str,
    synced: bool,
    provider: String,
    lrc: Option<String>,
    plain: Option<String>,
    score: Option<f32>,
    matched_artist: Option<String>,
    matched_title: Option<String>,
    matched_album: Option<String>,
    matched_duration_ms: Option<i32>,
}

impl StoredLyrics {
    fn missing(track_id: Uuid) -> Self {
        Self {
            track_id,
            status: "missing",
            synced: false,
            provider: "none".to_string(),
            lrc: None,
            plain: None,
            score: None,
            matched_artist: None,
            matched_title: None,
            matched_album: None,
            matched_duration_ms: None,
        }
    }
}

fn stored_from_candidate(track_id: Uuid, candidate: &Candidate) -> StoredLyrics {
    if candidate.instrumental {
        return StoredLyrics {
            track_id,
            status: "instrumental",
            synced: false,
            provider: candidate.provider.to_string(),
            lrc: None,
            plain: None,
            score: Some(candidate.score as f32),
            matched_artist: candidate.matched_artist.clone(),
            matched_title: candidate.matched_title.clone(),
            matched_album: candidate.matched_album.clone(),
            matched_duration_ms: candidate.matched_duration_ms,
        };
    }

    let lrc = candidate
        .lrc
        .clone()
        .filter(|text| text.lines().any(starts_with_lrc_timestamp));
    let synced = lrc.is_some();
    let plain = candidate
        .plain
        .clone()
        .or_else(|| lrc.as_deref().map(strip_lrc))
        .map(|text| clean_text(&text))
        .filter(|text| !text.is_empty());

    StoredLyrics {
        track_id,
        status: "available",
        synced,
        provider: candidate.provider.to_string(),
        lrc,
        plain,
        score: Some(candidate.score as f32),
        matched_artist: candidate.matched_artist.clone(),
        matched_title: candidate.matched_title.clone(),
        matched_album: candidate.matched_album.clone(),
        matched_duration_ms: candidate.matched_duration_ms,
    }
}

async fn upsert_lyrics(db: &sqlx::PgPool, stored: &StoredLyrics) -> Result<(), AppError> {
    sqlx::query(
        r#"
        INSERT INTO track_lyrics
          (track_id, status, synced, provider, lrc, plain, score, matched_artist,
           matched_title, matched_album, matched_duration_ms, fetched_at, updated_at)
        VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,now(),now())
        ON CONFLICT (track_id) DO UPDATE SET
            status = EXCLUDED.status,
            synced = EXCLUDED.synced,
            provider = EXCLUDED.provider,
            lrc = EXCLUDED.lrc,
            plain = EXCLUDED.plain,
            score = EXCLUDED.score,
            matched_artist = EXCLUDED.matched_artist,
            matched_title = EXCLUDED.matched_title,
            matched_album = EXCLUDED.matched_album,
            matched_duration_ms = EXCLUDED.matched_duration_ms,
            fetched_at = now(),
            updated_at = now()
        "#,
    )
    .bind(stored.track_id)
    .bind(stored.status)
    .bind(stored.synced)
    .bind(&stored.provider)
    .bind(&stored.lrc)
    .bind(&stored.plain)
    .bind(stored.score)
    .bind(&stored.matched_artist)
    .bind(&stored.matched_title)
    .bind(&stored.matched_album)
    .bind(stored.matched_duration_ms)
    .execute(db)
    .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Providers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Candidate {
    provider: &'static str,
    synced: bool,
    lrc: Option<String>,
    plain: Option<String>,
    instrumental: bool,
    score: f64,
    matched_artist: Option<String>,
    matched_title: Option<String>,
    matched_album: Option<String>,
    matched_duration_ms: Option<i32>,
}

impl Candidate {
    fn has_lyrics(&self) -> bool {
        let synced_ok = self
            .lrc
            .as_deref()
            .map(|text| usable(&strip_lrc(text)) || usable(text))
            .unwrap_or(false);
        let plain_ok = self.plain.as_deref().map(usable).unwrap_or(false);
        synced_ok || plain_ok
    }

    fn tier(&self) -> u8 {
        if self.instrumental {
            2
        } else if self.synced {
            0
        } else {
            match self.provider {
                "embedded" => 1,
                "lrclib" => 2,
                "lyricsovh" => 3,
                _ => 4,
            }
        }
    }
}

fn provider_rank(provider: &str) -> u8 {
    match provider {
        "embedded" => 0,
        "lrclib" => 1,
        "lyricsovh" => 2,
        _ => 3,
    }
}

fn choose_best(candidates: &[Candidate]) -> Option<&Candidate> {
    candidates.iter().min_by(|a, b| {
        a.tier()
            .cmp(&b.tier())
            .then_with(|| b.score.total_cmp(&a.score))
            .then_with(|| provider_rank(a.provider).cmp(&provider_rank(b.provider)))
    })
}

async fn embedded_candidate(state: &AppState, track_id: Uuid) -> Option<Candidate> {
    let storage_path: Option<String> = sqlx::query_scalar(
        r#"
        SELECT storage_path FROM audio_files
        WHERE track_id = $1 AND status = 'ready' AND scope IN ('library', 'preview')
        ORDER BY CASE WHEN scope = 'library' THEN 0 ELSE 1 END,
                 is_lossless DESC, bit_depth DESC NULLS LAST,
                 sample_rate DESC NULLS LAST, bitrate_bps DESC NULLS LAST,
                 created_at ASC
        LIMIT 1
        "#,
    )
    .bind(track_id)
    .fetch_optional(&state.db)
    .await
    .ok()
    .flatten();
    let storage_path = storage_path?;

    let path = state.storage.absolute(&storage_path);
    let ffprobe = state.cfg.ffprobe.clone();
    let output = {
        let permit = state.ffmpeg_sem.acquire().await.ok()?;
        let command = Command::new(&ffprobe)
            .args(["-v", "error", "-show_entries", "format_tags", "-of", "json"])
            .arg(&path)
            .kill_on_drop(true)
            .output();
        let result = tokio::time::timeout(Duration::from_secs(20), command).await;
        drop(permit);
        match result {
            Ok(Ok(output)) if output.status.success() => output.stdout,
            Ok(Ok(output)) => {
                tracing::warn!(
                    track_id = %track_id,
                    status = ?output.status.code(),
                    "ffprobe failed while reading lyrics tags"
                );
                return None;
            }
            Ok(Err(error)) => {
                tracing::warn!(track_id = %track_id, error = %error, "cannot run ffprobe for lyrics");
                return None;
            }
            Err(_) => {
                tracing::warn!(track_id = %track_id, "ffprobe timed out while reading lyrics tags");
                return None;
            }
        }
    };

    let value: Value = serde_json::from_slice(&output).ok()?;
    let tags = value.pointer("/format/tags")?.as_object()?;
    let mut best: Option<(bool, String)> = None;
    for (key, value) in tags {
        let key = key.to_lowercase();
        if !(key == "lyrics"
            || key == "syncedlyrics"
            || key == "unsyncedlyrics"
            || key.contains("lyrics"))
        {
            continue;
        }
        let Some(text) = value.as_str() else {
            continue;
        };
        let text = clean_text(text);
        if !usable(&text) {
            continue;
        }
        let synced = text.lines().any(starts_with_lrc_timestamp);
        let better = match &best {
            None => true,
            Some((best_synced, best_text)) => {
                (synced && !*best_synced)
                    || (synced == *best_synced && text.chars().count() > best_text.chars().count())
            }
        };
        if better {
            best = Some((synced, text));
        }
    }
    let (synced, text) = best?;
    let lrc = synced.then(|| text.clone());
    let plain = if synced { strip_lrc(&text) } else { text };
    let plain = Some(plain).filter(|text| !text.is_empty());

    Some(Candidate {
        provider: "embedded",
        synced,
        lrc,
        plain,
        instrumental: false,
        score: 1.0,
        matched_artist: None,
        matched_title: None,
        matched_album: None,
        matched_duration_ms: None,
    })
}

async fn lrclib_candidates(state: &AppState, meta: &TrackMeta) -> Result<Vec<Candidate>> {
    let mut candidates = Vec::new();
    let mut get_candidate: Option<Candidate> = None;

    if let Some(value) = lrclib_get(state, meta).await? {
        get_candidate = lrclib_candidate(meta, &value);
        if let Some(candidate) = &get_candidate {
            candidates.push(candidate.clone());
        }
    }

    let needs_search = match &get_candidate {
        Some(candidate) => !candidate.synced && !candidate.instrumental,
        None => true,
    };
    if !needs_search {
        return Ok(candidates);
    }

    let variants = search_variants(meta);
    for (track_name, artist_name) in variants {
        let values = lrclib_search(state, &track_name, &artist_name).await?;
        let mut found_synced = false;
        for value in values {
            if let Some(candidate) = lrclib_candidate(meta, &value) {
                if candidate.synced {
                    found_synced = true;
                }
                candidates.push(candidate);
            }
        }
        if found_synced {
            break;
        }
    }

    Ok(candidates)
}

async fn lrclib_get(state: &AppState, meta: &TrackMeta) -> Result<Option<Value>> {
    let mut request = state
        .http
        .get(format!("{LRCLIB_BASE}/api/get"))
        .query(&[("track_name", meta.title.as_str())]);
    if let Some(artist) = meta.artist.as_deref().filter(|value| !value.is_empty()) {
        request = request.query(&[("artist_name", artist)]);
    }
    if let Some(album) = meta.album.as_deref().filter(|value| !value.is_empty()) {
        request = request.query(&[("album_name", album)]);
    }
    if let Some(duration_ms) = meta.duration_ms {
        let seconds = (duration_ms as f64 / 1000.0).round() as i64;
        request = request.query(&[("duration", seconds)]);
    }

    pace_lrclib().await;
    let response = request
        .timeout(PROVIDER_TIMEOUT)
        .send()
        .await
        .context("LRCLIB get request failed")?;
    if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        let wait = retry_after(&response);
        note_lrclib_rate_limit(wait).await;
        bail!(
            "LRCLIB get rate limited (429); retry in {}s",
            wait.as_secs()
        );
    }
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        bail!("LRCLIB get returned HTTP {}", response.status());
    }
    let value = response.json::<Value>().await.context("LRCLIB get body")?;
    Ok(Some(value))
}

async fn lrclib_search(
    state: &AppState,
    track_name: &str,
    artist_name: &str,
) -> Result<Vec<Value>> {
    let mut request = state
        .http
        .get(format!("{LRCLIB_BASE}/api/search"))
        .query(&[("track_name", track_name)]);
    if !artist_name.is_empty() {
        request = request.query(&[("artist_name", artist_name)]);
    }
    pace_lrclib().await;
    let response = request
        .timeout(PROVIDER_TIMEOUT)
        .send()
        .await
        .context("LRCLIB search request failed")?;
    if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        let wait = retry_after(&response);
        note_lrclib_rate_limit(wait).await;
        bail!(
            "LRCLIB search rate limited (429); retry in {}s",
            wait.as_secs()
        );
    }
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(Vec::new());
    }
    if !response.status().is_success() {
        bail!("LRCLIB search returned HTTP {}", response.status());
    }
    let value = response
        .json::<Value>()
        .await
        .context("LRCLIB search body")?;
    Ok(value.as_array().cloned().unwrap_or_default())
}

fn lrclib_candidate(meta: &TrackMeta, value: &Value) -> Option<Candidate> {
    let track_name = value.get("trackName").and_then(Value::as_str)?;
    let artist_name = value
        .get("artistName")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let album_name = value
        .get("albumName")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let duration_secs = value.get("duration").and_then(json_f64);
    let score = match_score(
        &meta.title,
        meta.artist.as_deref(),
        meta.duration_ms,
        track_name,
        artist_name,
        duration_secs,
    )?;

    let instrumental = value
        .get("instrumental")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let synced_text = value
        .get("syncedLyrics")
        .and_then(Value::as_str)
        .map(clean_text)
        .filter(|text| is_lrc(text));
    let plain_text = value
        .get("plainLyrics")
        .and_then(Value::as_str)
        .map(clean_text)
        .filter(|text| !text.is_empty());

    let lrc = synced_text;
    let synced = lrc.is_some();
    let plain = plain_text
        .or_else(|| lrc.as_deref().map(strip_lrc))
        .map(|text| clean_text(&text))
        .filter(|text| !text.is_empty());

    let candidate = Candidate {
        provider: "lrclib",
        synced,
        lrc,
        plain,
        instrumental,
        score,
        matched_artist: non_empty(artist_name),
        matched_title: non_empty(track_name),
        matched_album: non_empty(album_name),
        matched_duration_ms: duration_secs.map(|seconds| (seconds * 1000.0).round() as i32),
    };
    if candidate.instrumental || candidate.has_lyrics() {
        Some(candidate)
    } else {
        None
    }
}

async fn lyrics_ovh_candidate(state: &AppState, meta: &TrackMeta) -> Result<Option<Candidate>> {
    let Some(artist) = meta.artist.as_deref().filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    if meta.title.is_empty() {
        return Ok(None);
    }
    let url = format!(
        "{LYRICS_OVH_BASE}/{}/{}",
        urlencoding::encode(artist),
        urlencoding::encode(&meta.title)
    );
    let response = state
        .http
        .get(url)
        .timeout(PROVIDER_TIMEOUT)
        .send()
        .await
        .context("lyrics.ovh request failed")?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        bail!("lyrics.ovh returned HTTP {}", response.status());
    }
    let value = response.json::<Value>().await.context("lyrics.ovh body")?;
    let Some(text) = value.get("lyrics").and_then(Value::as_str) else {
        return Ok(None);
    };
    let text = clean_text(text);
    if !usable(&text) {
        return Ok(None);
    }

    Ok(Some(Candidate {
        provider: "lyricsovh",
        synced: false,
        lrc: None,
        plain: Some(text),
        instrumental: false,
        score: 0.5,
        matched_artist: Some(artist.to_string()),
        matched_title: Some(meta.title.clone()),
        matched_album: meta.album.clone(),
        matched_duration_ms: meta.duration_ms,
    }))
}

fn search_variants(meta: &TrackMeta) -> Vec<(String, String)> {
    let artist = meta.artist.clone().unwrap_or_default();
    let mut variants = Vec::new();
    if !meta.title.is_empty() {
        variants.push((meta.title.clone(), artist.clone()));
    }
    if !artist.is_empty() {
        variants.push((format!("{artist} {}", meta.title), String::new()));
    }
    if !meta.title.is_empty() {
        variants.push((meta.title.clone(), String::new()));
    }
    let mut unique = Vec::new();
    for variant in variants {
        if !unique.contains(&variant) {
            unique.push(variant);
        }
    }
    unique.truncate(3);
    unique
}

// ---------------------------------------------------------------------------
// Pure matching and LRC helpers
// ---------------------------------------------------------------------------

fn normalize(text: &str) -> String {
    let decomposed: String = text.nfkd().filter(|ch| !is_combining_mark(*ch)).collect();
    let mut cleaned = String::with_capacity(decomposed.len());
    for ch in decomposed.to_lowercase().chars() {
        if ch.is_alphanumeric() {
            cleaned.push(ch);
        } else {
            cleaned.push(' ');
        }
    }
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn similarity(a: &str, b: &str) -> f64 {
    token_set_ratio(a, b).max(partial_ratio(a, b))
}

/// Score an LRCLIB candidate against the catalog track. `None` means the
/// candidate is not a credible match (title/artist threshold or duration
/// gate). The returned score is in `0..=1`.
fn match_score(
    title: &str,
    artist: Option<&str>,
    duration_ms: Option<i32>,
    candidate_title: &str,
    candidate_artist: &str,
    candidate_duration_secs: Option<f64>,
) -> Option<f64> {
    let title_similarity = similarity(&normalize(title), &normalize(candidate_title));
    if title_similarity < 74.0 {
        return None;
    }

    let artist_norm = artist.map(normalize).unwrap_or_default();
    let artist_similarity = if artist_norm.is_empty() {
        100.0
    } else {
        let score = similarity(&artist_norm, &normalize(candidate_artist));
        if score < 58.0 {
            return None;
        }
        score
    };

    if let (Some(track_ms), Some(candidate_secs)) = (duration_ms, candidate_duration_secs) {
        if candidate_secs > 0.0 && (track_ms as f64 / 1000.0 - candidate_secs).abs() > 20.0 {
            return None;
        }
    }

    Some(if artist_norm.is_empty() {
        title_similarity / 100.0
    } else {
        (0.7 * title_similarity + 0.3 * artist_similarity) / 100.0
    })
}

fn clean_text(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim_matches('\u{feff}')
        .trim()
        .to_string()
}

fn non_empty(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn usable(text: &str) -> bool {
    text.chars().count() >= 20 && text.lines().filter(|line| !line.trim().is_empty()).count() >= 2
}

fn is_timestamp_body(body: &str) -> bool {
    let Some((minutes, rest)) = body.split_once(':') else {
        return false;
    };
    if minutes.is_empty()
        || minutes.len() > 3
        || !minutes.chars().all(|ch| ch.is_ascii_digit())
        || rest.len() < 2
    {
        return false;
    }
    rest.as_bytes()[..2].iter().all(u8::is_ascii_digit)
}

fn starts_with_lrc_timestamp(line: &str) -> bool {
    let line = line.trim_start();
    let Some(rest) = line.strip_prefix('[') else {
        return false;
    };
    let Some(end) = rest.find(']') else {
        return false;
    };
    is_timestamp_body(&rest[..end])
}

fn is_lrc(text: &str) -> bool {
    text.lines()
        .filter(|line| starts_with_lrc_timestamp(line))
        .count()
        >= 2
}

fn strip_lrc(text: &str) -> String {
    let mut lines = Vec::new();
    for raw in text.lines() {
        let mut line = raw.trim_start();
        while let Some(rest) = line.strip_prefix('[') {
            let Some(end) = rest.find(']') else {
                break;
            };
            if !is_timestamp_body(&rest[..end]) {
                break;
            }
            line = rest[end + 1..].trim_start();
        }
        let line = line.trim_end();
        if line.is_empty() {
            continue;
        }
        if is_metadata_tag(line) {
            continue;
        }
        lines.push(line.to_string());
    }
    lines.join("\n")
}

fn is_metadata_tag(line: &str) -> bool {
    let Some(inner) = line
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    else {
        return false;
    };
    let Some((key, _)) = inner.split_once(':') else {
        return false;
    };
    matches!(
        key.trim().to_ascii_lowercase().as_str(),
        "ar" | "ti" | "al" | "by" | "offset" | "length" | "re" | "ve" | "au"
    )
}

fn json_f64(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_i64().map(|number| number as f64))
        .or_else(|| value.as_u64().map(|number| number as f64))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(
        provider: &'static str,
        synced: bool,
        score: f64,
        instrumental: bool,
    ) -> Candidate {
        Candidate {
            provider,
            synced,
            lrc: synced.then(|| "[00:01.00]a\n[00:02.00]b".to_string()),
            plain: Some("a sufficiently long plain lyric line\nsecond lyric line".to_string()),
            instrumental,
            score,
            matched_artist: None,
            matched_title: None,
            matched_album: None,
            matched_duration_ms: None,
        }
    }

    #[test]
    fn normalization_handles_unicode_and_punctuation() {
        assert_eq!(normalize("Beyoncé – Halo!"), "beyonce halo");
        assert_eq!(normalize("  Mötley   Crüe  "), "motley crue");
        assert_eq!(normalize(""), "");
    }

    #[test]
    fn lrc_detection_and_cleanup() {
        let lrc = "[00:12.00]First line\n[00:15.50]Second line";
        assert!(is_lrc(lrc));
        assert!(!is_lrc("[00:12.00]only one timestamp line"));
        assert!(!is_lrc("plain lyrics without timestamps\nsecond line"));
        assert_eq!(strip_lrc(lrc), "First line\nSecond line");
        assert_eq!(
            strip_lrc("[ar:Artist]\n[00:01.00]One\n[00:02.00]Two"),
            "One\nTwo"
        );
        assert_eq!(strip_lrc("[Chorus]\n[00:01.00]One"), "[Chorus]\nOne");
    }

    #[test]
    fn usable_requires_length_and_lines() {
        assert!(!usable("too short"));
        assert!(!usable("this line is long enough but alone"));
        assert!(usable(
            "this line is long enough\nand this is a second line"
        ));
    }

    #[test]
    fn scoring_accepts_exact_and_rejects_mismatches() {
        let score = match_score(
            "Halo",
            Some("Beyoncé"),
            Some(230_000),
            "Halo",
            "Beyonce",
            Some(230.0),
        )
        .expect("exact match");
        assert!(score > 0.95);

        assert!(match_score(
            "Halo",
            Some("Beyoncé"),
            Some(230_000),
            "Halo",
            "Beyonce",
            Some(999.0),
        )
        .is_none());
        assert!(match_score(
            "Halo",
            Some("Beyoncé"),
            Some(230_000),
            "Completely Different Song",
            "Beyonce",
            Some(230.0),
        )
        .is_none());
        assert!(match_score(
            "Halo",
            Some("Beyoncé"),
            Some(230_000),
            "Halo",
            "Some Other Artist",
            Some(230.0),
        )
        .is_none());
    }

    #[test]
    fn scoring_known_candidate_duration_does_not_gate_unknown_track_duration() {
        assert!(match_score(
            "Halo",
            Some("Beyonce"),
            None,
            "Halo",
            "Beyonce",
            Some(999.0)
        )
        .is_some());
    }

    #[test]
    fn synced_beats_embedded_plain() {
        let embedded = candidate("embedded", false, 1.0, false);
        let synced = candidate("lrclib", true, 0.6, false);
        let candidates = [embedded, synced];
        let best = choose_best(&candidates).expect("candidate");
        assert_eq!(best.provider, "lrclib");
        assert!(best.synced);
    }

    #[test]
    fn embedded_plain_beats_lrclib_plain_and_lyricsovh_is_last() {
        let embedded = candidate("embedded", false, 0.7, false);
        let lrclib = candidate("lrclib", false, 0.9, false);
        let ovh = candidate("lyricsovh", false, 0.95, false);
        let candidates = [ovh.clone(), lrclib.clone(), embedded];
        let best = choose_best(&candidates).expect("candidate");
        assert_eq!(best.provider, "embedded");

        let candidates = [ovh, lrclib];
        let best = choose_best(&candidates).expect("candidate");
        assert_eq!(best.provider, "lrclib");
    }

    #[test]
    fn higher_score_wins_inside_the_same_tier() {
        let low = candidate("lrclib", false, 0.5, false);
        let high = candidate("lrclib", false, 0.9, false);
        let candidates = [low, high];
        assert_eq!(choose_best(&candidates).expect("candidate").score, 0.9);
    }

    #[test]
    fn instrumental_lrclib_beats_last_resort_plain() {
        let instrumental = candidate("lrclib", false, 0.8, true);
        let ovh = candidate("lyricsovh", false, 0.9, false);
        let candidates = [ovh, instrumental];
        let best = choose_best(&candidates).expect("candidate");
        assert!(best.instrumental);
        assert_eq!(best.provider, "lrclib");
    }

    #[test]
    fn search_variants_are_capped_at_three() {
        let meta = TrackMeta {
            title: "Title".into(),
            artist: Some("Artist".into()),
            album: None,
            duration_ms: None,
        };
        let variants = search_variants(&meta);
        assert!(variants.len() <= 3);
        assert!(variants
            .iter()
            .any(|(track, artist)| track == "Title" && artist == "Artist"));
        assert!(variants.iter().any(|(track, _)| track == "Artist Title"));
        assert!(variants
            .iter()
            .any(|(track, artist)| track == "Title" && artist.is_empty()));
    }

    #[test]
    fn json_duration_accepts_numbers_and_integers() {
        assert_eq!(json_f64(&json!(230.4)), Some(230.4));
        assert_eq!(json_f64(&json!(230)), Some(230.0));
        assert_eq!(json_f64(&json!("230")), None);
    }
}
