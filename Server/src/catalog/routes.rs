//! Catalog HTTP routes.

use std::sync::atomic::Ordering;
use std::time::Instant;

use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::acquisition::identity::{parse_link, split_artist_title, Track as CanonicalTrack};
use crate::auth::extractors::AuthUser;
use crate::catalog::{covers, search, AlbumDto, ArtistDto, AudioVariantDto, TrackDto};
use crate::error::{ApiResult, AppError};
use crate::jobs::queue;
use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct ListResponse<T> {
    pub items: Vec<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct LimitQuery {
    pub limit: Option<i64>,
    pub cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    pub q: String,
    #[serde(default)]
    pub r#type: Option<String>,
    pub limit: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct TrackQuery {
    pub q: Option<String>,
    pub artist_id: Option<Uuid>,
    pub album_id: Option<Uuid>,
    pub has_audio: Option<bool>,
    pub entitled: Option<bool>,
    pub sort: Option<String>,
    pub limit: Option<i64>,
    pub cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct AlbumQuery {
    pub q: Option<String>,
    pub artist_id: Option<Uuid>,
    pub limit: Option<i64>,
    pub cursor: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ArtistQuery {
    pub q: Option<String>,
    pub limit: Option<i64>,
    pub cursor: Option<String>,
}

pub async fn search_local(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<SearchQuery>,
) -> ApiResult<Json<search::SearchResults>> {
    if query.q.trim().is_empty() {
        return Err(AppError::validation("q is required"));
    }
    let key = format!("search:local:{}", user.id);
    if !state
        .limiter
        .check(&key, 60, std::time::Duration::from_secs(60))
        .await
    {
        return Err(AppError::RateLimited {
            retry_after_secs: 60,
        });
    }
    let types: Vec<String> = query
        .r#type
        .unwrap_or_else(|| "tracks,albums,artists".to_string())
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let started = Instant::now();
    let results = search::search_all(
        &state,
        user.id,
        query.q.trim(),
        &types,
        query.limit.unwrap_or(20),
    )
    .await?;
    state
        .search_stats
        .local_total
        .fetch_add(1, Ordering::Relaxed);
    if results.tracks.is_empty() && results.albums.is_empty() && results.artists.is_empty() {
        state
            .search_stats
            .local_empty
            .fetch_add(1, Ordering::Relaxed);
    }
    tracing::info!(
        user_id = %user.id,
        query = %query.q,
        tracks = results.tracks.len(),
        albums = results.albums.len(),
        artists = results.artists.len(),
        elapsed_ms = started.elapsed().as_millis() as u64,
        "local search completed"
    );
    Ok(Json(results))
}

#[derive(Debug, Serialize)]
pub struct RemoteTrackDto {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: f64,
    pub isrc: String,
    pub cover: String,
    pub source: String,
    pub deezer_id: Option<i64>,
}

pub async fn search_remote(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(query): Query<SearchQuery>,
) -> ApiResult<Json<ListResponse<RemoteTrackDto>>> {
    let q = query.q.trim();
    if q.is_empty() {
        return Err(AppError::validation("q is required"));
    }
    let key = format!("search:remote:{}", _user.id);
    if !state
        .limiter
        .check(&key, 60, std::time::Duration::from_secs(60))
        .await
    {
        return Err(AppError::RateLimited {
            retry_after_secs: 60,
        });
    }
    let limit = query.limit.unwrap_or(10).clamp(1, 25) as usize;
    let started = Instant::now();
    let mut candidates: Vec<CanonicalTrack> = Vec::new();
    if let Some(link) = parse_link(q) {
        match state.deezer.link(&state.http, &link.kind, &link.id).await {
            Ok(tracks) => candidates = tracks.into_iter().take(limit).collect(),
            Err(error) => {
                tracing::warn!(%error, "remote link lookup failed, falling back to text search");
            }
        }
    }
    if candidates.is_empty() {
        let (artist, title) = split_artist_title(q);
        candidates = match state
            .deezer
            .search_checked(&state.http, &title, &artist, limit)
            .await
        {
            Ok(tracks) => tracks,
            Err(error) => {
                state
                    .search_stats
                    .remote_failed
                    .fetch_add(1, Ordering::Relaxed);
                tracing::warn!(
                    %error,
                    query = %q,
                    elapsed_ms = started.elapsed().as_millis() as u64,
                    "remote search failed"
                );
                return Err(AppError::upstream(
                    "search_unavailable",
                    "The music catalog is temporarily unavailable. Try again in a moment.",
                ));
            }
        };
    }
    let items: Vec<RemoteTrackDto> = candidates
        .into_iter()
        .map(|t| RemoteTrackDto {
            title: t.title,
            artist: t.artist,
            album: t.album,
            duration: t.duration,
            isrc: t.isrc,
            cover: t.cover,
            source: t.source,
            deezer_id: t.deezer_id,
        })
        .collect();
    state
        .search_stats
        .remote_total
        .fetch_add(1, Ordering::Relaxed);
    if items.is_empty() {
        state
            .search_stats
            .remote_empty
            .fetch_add(1, Ordering::Relaxed);
    }
    tracing::info!(
        user_id = %_user.id,
        query = %q,
        results = items.len(),
        elapsed_ms = started.elapsed().as_millis() as u64,
        "remote search completed"
    );
    Ok(Json(ListResponse {
        items,
        next_cursor: None,
    }))
}

/// Candidate metadata from a remote provider (Deezer today).
///
/// `resolve` turns one of these into a catalog track so the client can then
/// preview, save or add it to a playlist. Every field except `title` is
/// optional; identity falls back to normalized title/artist/duration.
#[derive(Debug, Deserialize)]
pub struct ResolveRequest {
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub duration: f64,
    #[serde(default)]
    pub isrc: String,
    #[serde(default)]
    pub deezer_id: Option<i64>,
    #[serde(default)]
    pub cover: String,
    #[serde(default)]
    pub track_no: Option<i32>,
    #[serde(default)]
    pub year: String,
}

pub async fn resolve_track(
    State(state): State<AppState>,
    user: AuthUser,
    Json(body): Json<ResolveRequest>,
) -> ApiResult<Json<TrackDto>> {
    let canonical = body.into_canonical()?;
    let key = format!("search:{}", user.id);
    if !state
        .limiter
        .check(&key, 60, std::time::Duration::from_secs(60))
        .await
    {
        return Err(AppError::RateLimited {
            retry_after_secs: 60,
        });
    }

    let track_id = crate::catalog::match_or_create(&state.db, &canonical).await?;
    if let Err(error) =
        covers::ensure_track_cover(&state, track_id, Some(canonical.cover.as_str())).await
    {
        tracing::debug!(%error, "cover backfill failed");
    }
    let track = search::get_track(&state, user.id, track_id)
        .await?
        .ok_or_else(|| AppError::internal("resolved track disappeared"))?;
    Ok(Json(track))
}

impl ResolveRequest {
    /// Validate and normalize a remote candidate into the catalog identity
    /// type. Idempotent and side-effect free so it can be unit tested.
    pub fn into_canonical(self) -> ApiResult<CanonicalTrack> {
        let title = self.title.trim();
        if title.is_empty() {
            return Err(AppError::validation("title is required"));
        }
        if title.chars().count() > 512 {
            return Err(AppError::validation("title is too long"));
        }
        let duration = if self.duration.is_finite() && self.duration > 0.0 {
            self.duration
        } else {
            0.0
        };
        Ok(CanonicalTrack {
            title: title.to_string(),
            artist: self.artist.trim().to_string(),
            album: self.album.trim().to_string(),
            duration,
            isrc: self.isrc.trim().to_string(),
            track_no: self.track_no,
            year: self.year.trim().to_string(),
            deezer_id: self.deezer_id,
            cover: self.cover.trim().to_string(),
            source: if self.deezer_id.is_some() {
                "deezer".to_string()
            } else {
                "text".to_string()
            },
            ..Default::default()
        })
    }
}

pub async fn list_tracks(
    State(state): State<AppState>,
    user: AuthUser,
    Query(query): Query<TrackQuery>,
) -> ApiResult<Json<ListResponse<TrackDto>>> {
    let page = search::Pagination::parse(query.limit, query.cursor.as_deref());
    let items = search::list_tracks(
        &state,
        user.id,
        query.q.as_deref(),
        query.artist_id,
        query.album_id,
        query.has_audio,
        query.entitled.unwrap_or(false),
        false,
        search::TrackOrder::parse(query.sort.as_deref(), search::TrackOrder::Relevance),
        page,
    )
    .await?;
    let next_cursor = page.next_cursor(items.len());
    Ok(Json(ListResponse { items, next_cursor }))
}

pub async fn get_track(
    State(state): State<AppState>,
    user: AuthUser,
    Path(track_id): Path<Uuid>,
) -> ApiResult<Json<TrackDetail>> {
    let track = search::get_track(&state, user.id, track_id)
        .await?
        .ok_or_else(|| AppError::not_found("track_not_found", "Track not found"))?;
    let audio = track_audio_variants(&state, user.id, track_id).await?;
    Ok(Json(TrackDetail { track, audio }))
}

#[derive(Debug, Serialize)]
pub struct TrackDetail {
    #[serde(flatten)]
    pub track: TrackDto,
    pub audio: Vec<AudioVariantDto>,
}

async fn track_audio_variants(
    state: &AppState,
    user_id: Uuid,
    track_id: Uuid,
) -> ApiResult<Vec<AudioVariantDto>> {
    let rows = sqlx::query_as::<_, AudioRow>(
        r#"
        SELECT DISTINCT ON (af.id)
               af.id, af.quality_tier, af.codec, af.bit_depth, af.sample_rate,
               af.bitrate_bps, af.duration_ms, af.size_bytes, af.provenance,
               af.source, af.scope, af.status, af.is_lossless, af.created_at
        FROM audio_files af
        LEFT JOIN previews p ON p.audio_file_id = af.id
        WHERE af.track_id = $1 AND af.status = 'ready'
          AND (af.scope = 'library' OR p.user_id = $2)
        ORDER BY af.id, af.created_at
        "#,
    )
    .bind(track_id)
    .bind(user_id)
    .fetch_all(&state.db)
    .await?;
    let mut out: Vec<AudioVariantDto> = rows.into_iter().map(Into::into).collect();
    out.sort_by(|a, b| {
        b.is_lossless
            .cmp(&a.is_lossless)
            .then_with(|| b.bit_depth.unwrap_or(0).cmp(&a.bit_depth.unwrap_or(0)))
            .then_with(|| b.sample_rate.unwrap_or(0).cmp(&a.sample_rate.unwrap_or(0)))
    });
    Ok(out)
}

#[derive(sqlx::FromRow)]
struct AudioRow {
    id: Uuid,
    quality_tier: String,
    codec: String,
    bit_depth: Option<i32>,
    sample_rate: Option<i32>,
    bitrate_bps: Option<i32>,
    duration_ms: Option<i32>,
    size_bytes: i64,
    provenance: String,
    source: String,
    scope: String,
    status: String,
    is_lossless: bool,
    created_at: chrono::DateTime<chrono::Utc>,
}

impl From<AudioRow> for AudioVariantDto {
    fn from(r: AudioRow) -> Self {
        AudioVariantDto {
            id: r.id,
            quality_tier: r.quality_tier,
            codec: r.codec,
            bit_depth: r.bit_depth,
            sample_rate: r.sample_rate,
            bitrate_bps: r.bitrate_bps.map(|v| v as i64),
            duration_ms: r.duration_ms,
            size_bytes: r.size_bytes,
            provenance: r.provenance,
            source: r.source,
            scope: r.scope,
            status: r.status,
            is_lossless: r.is_lossless,
            created_at: r.created_at,
        }
    }
}

pub async fn list_albums(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(query): Query<AlbumQuery>,
) -> ApiResult<Json<ListResponse<AlbumDto>>> {
    let page = search::Pagination::parse(query.limit, query.cursor.as_deref());
    let items = search::list_albums(&state, query.q.as_deref(), query.artist_id, page).await?;
    let next_cursor = page.next_cursor(items.len());
    Ok(Json(ListResponse { items, next_cursor }))
}

pub async fn get_album(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(album_id): Path<Uuid>,
) -> ApiResult<Json<AlbumDto>> {
    search::get_album(&state, album_id)
        .await?
        .map(Json)
        .ok_or_else(|| AppError::not_found("not_found", "Album not found"))
}

pub async fn album_tracks(
    State(state): State<AppState>,
    user: AuthUser,
    Path(album_id): Path<Uuid>,
    Query(query): Query<LimitQuery>,
) -> ApiResult<Json<ListResponse<TrackDto>>> {
    let page = search::Pagination::parse(query.limit, query.cursor.as_deref());
    let items = search::list_tracks(
        &state,
        user.id,
        None,
        None,
        Some(album_id),
        None,
        false,
        false,
        search::TrackOrder::Album,
        page,
    )
    .await?;
    let next_cursor = page.next_cursor(items.len());
    Ok(Json(ListResponse { items, next_cursor }))
}

pub async fn list_artists(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(query): Query<ArtistQuery>,
) -> ApiResult<Json<ListResponse<ArtistDto>>> {
    let page = search::Pagination::parse(query.limit, query.cursor.as_deref());
    let items = search::list_artists(&state, query.q.as_deref(), page).await?;
    let next_cursor = page.next_cursor(items.len());
    Ok(Json(ListResponse { items, next_cursor }))
}

pub async fn get_artist(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(artist_id): Path<Uuid>,
) -> ApiResult<Json<ArtistDto>> {
    search::get_artist(&state, artist_id)
        .await?
        .map(Json)
        .ok_or_else(|| AppError::not_found("not_found", "Artist not found"))
}

pub async fn artist_albums(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(artist_id): Path<Uuid>,
    Query(query): Query<LimitQuery>,
) -> ApiResult<Json<ListResponse<AlbumDto>>> {
    let page = search::Pagination::parse(query.limit, query.cursor.as_deref());
    let items = search::list_albums(&state, None, Some(artist_id), page).await?;
    let next_cursor = page.next_cursor(items.len());
    Ok(Json(ListResponse { items, next_cursor }))
}

pub async fn artist_tracks(
    State(state): State<AppState>,
    user: AuthUser,
    Path(artist_id): Path<Uuid>,
    Query(query): Query<LimitQuery>,
) -> ApiResult<Json<ListResponse<TrackDto>>> {
    let page = search::Pagination::parse(query.limit, query.cursor.as_deref());
    let items = search::list_tracks(
        &state,
        user.id,
        None,
        Some(artist_id),
        None,
        None,
        false,
        false,
        search::TrackOrder::Artist,
        page,
    )
    .await?;
    let next_cursor = page.next_cursor(items.len());
    Ok(Json(ListResponse { items, next_cursor }))
}

pub async fn track_cover(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(track_id): Path<Uuid>,
) -> ApiResult<axum::response::Response> {
    let mut cover_id = covers::cover_id_for_track(&state.db, track_id).await?;
    // Tracks resolved before artwork was cached have no cover yet. Backfill it
    // lazily once from Deezer so old library entries gain thumbnails too.
    if cover_id.is_none() {
        let (deezer_id, isrc) = sqlx::query_as::<_, (Option<i64>, Option<String>)>(
            "SELECT deezer_id, isrc FROM tracks WHERE id = $1",
        )
        .bind(track_id)
        .fetch_optional(&state.db)
        .await?
        .unwrap_or((None, None));
        if deezer_id.is_some() || isrc.is_some() {
            let lookup = async {
                match deezer_id {
                    Some(id) => state
                        .deezer
                        .link(&state.http, "deezer_track", &id.to_string())
                        .await
                        .ok()
                        .and_then(|tracks| tracks.into_iter().next()),
                    None => match isrc {
                        Some(isrc) => state
                            .deezer
                            .by_isrc(&state.http, &isrc)
                            .await
                            .ok()
                            .flatten(),
                        None => None,
                    },
                }
            };
            // Never hold a cover request for long; the next render retries.
            let found = tokio::time::timeout(std::time::Duration::from_secs(8), lookup)
                .await
                .ok()
                .flatten();
            if let Some(track) = found {
                if !track.cover.is_empty()
                    && covers::ensure_track_cover(&state, track_id, Some(&track.cover))
                        .await
                        .is_ok()
                {
                    cover_id = covers::cover_id_for_track(&state.db, track_id).await?;
                }
            }
        }
    }
    covers::serve_cover(&state, cover_id).await
}

pub async fn album_cover(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(album_id): Path<Uuid>,
) -> ApiResult<axum::response::Response> {
    let cover_id = covers::cover_id_for_album(&state.db, album_id).await?;
    covers::serve_cover(&state, cover_id).await
}

pub async fn artist_image(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(artist_id): Path<Uuid>,
) -> ApiResult<axum::response::Response> {
    let cover_id = covers::cover_id_for_artist(&state.db, artist_id).await?;
    covers::serve_cover(&state, cover_id).await
}

#[derive(Debug, Serialize)]
pub struct JobAccepted {
    pub job_id: Option<Uuid>,
    pub status: &'static str,
}

pub async fn fetch_track(
    State(state): State<AppState>,
    user: AuthUser,
    Path(track_id): Path<Uuid>,
) -> ApiResult<Json<JobAccepted>> {
    require_track_exists(&state, track_id).await?;
    if !user.is_admin() && !is_entitled(&state, user.id, track_id).await? {
        return Err(AppError::not_entitled());
    }
    let job_id = queue::enqueue_fetch_audio_once(&state.db, Some(user.id), track_id).await?;
    Ok(Json(JobAccepted {
        job_id,
        status: if job_id.is_some() {
            "queued"
        } else {
            "already_queued"
        },
    }))
}

pub async fn save_track(
    State(state): State<AppState>,
    user: AuthUser,
    Path(track_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    require_track_exists(&state, track_id).await?;
    sqlx::query(
        "INSERT INTO user_library (user_id, track_id, added_via)
         VALUES ($1, $2, 'search')
         ON CONFLICT (user_id, track_id) DO UPDATE SET updated_at = now()",
    )
    .bind(user.id)
    .bind(track_id)
    .execute(&state.db)
    .await?;
    let ready: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM audio_files
          WHERE track_id = $1 AND status = 'ready' AND scope = 'library')",
    )
    .bind(track_id)
    .fetch_one(&state.db)
    .await?;
    if ready {
        return Ok(Json(serde_json::json!({"saved": true, "job_id": null})));
    }

    // A preview already on disk is promoted by renaming it; never download
    // the same track a second time.
    #[derive(sqlx::FromRow)]
    struct ActivePreview {
        id: Uuid,
        audio_file_id: Option<Uuid>,
        promoted_at: Option<chrono::DateTime<chrono::Utc>>,
    }
    let preview = sqlx::query_as::<_, ActivePreview>(
        "SELECT id, audio_file_id, promoted_at FROM previews
         WHERE user_id = $1 AND track_id = $2 AND expires_at > now()
         ORDER BY created_at DESC LIMIT 1",
    )
    .bind(user.id)
    .bind(track_id)
    .fetch_optional(&state.db)
    .await?;

    let job_id = if let Some(preview) = preview {
        if preview.promoted_at.is_none() {
            sqlx::query("UPDATE previews SET promoted_at = now() WHERE id = $1")
                .bind(preview.id)
                .execute(&state.db)
                .await?;
        }
        let scope = match preview.audio_file_id {
            Some(audio_id) => {
                sqlx::query_scalar::<_, String>("SELECT scope FROM audio_files WHERE id = $1")
                    .bind(audio_id)
                    .fetch_optional(&state.db)
                    .await?
            }
            None => None,
        };
        match scope.as_deref() {
            // The file is still a private preview: rename it into the library.
            Some("preview") => {
                let pending: bool = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM jobs
                     WHERE kind = 'promote_preview' AND status IN ('queued', 'running')
                       AND payload->>'preview_id' = $1)",
                )
                .bind(preview.id.to_string())
                .fetch_one(&state.db)
                .await?;
                if pending {
                    None
                } else {
                    let job = queue::enqueue(
                        &state.db,
                        crate::jobs::kinds::JobKind::PromotePreview,
                        Some(user.id),
                        serde_json::json!({
                            "preview_id": preview.id,
                            "track_id": track_id,
                        }),
                        None,
                    )
                    .await?;
                    Some(job.id)
                }
            }
            Some("library") => None,
            _ => {
                // No finished preview audio. If the preview download is still
                // queued/running it will see `promoted_at` and file itself as a
                // library track; otherwise fetch normally.
                let fetching: bool = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM jobs
                     WHERE kind = 'fetch_preview' AND status IN ('queued', 'running')
                       AND payload->>'preview_id' = $1)",
                )
                .bind(preview.id.to_string())
                .fetch_one(&state.db)
                .await?;
                if fetching {
                    None
                } else {
                    queue::enqueue_fetch_audio_once(&state.db, Some(user.id), track_id).await?
                }
            }
        }
    } else {
        queue::enqueue_fetch_audio_once(&state.db, Some(user.id), track_id).await?
    };
    Ok(Json(serde_json::json!({"saved": true, "job_id": job_id})))
}

pub async fn unsave_track(
    State(state): State<AppState>,
    user: AuthUser,
    Path(track_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    sqlx::query("DELETE FROM user_library WHERE user_id = $1 AND track_id = $2")
        .bind(user.id)
        .bind(track_id)
        .execute(&state.db)
        .await?;
    Ok(Json(serde_json::json!({"saved": false})))
}

pub async fn create_preview(
    State(state): State<AppState>,
    user: AuthUser,
    Path(track_id): Path<Uuid>,
) -> ApiResult<Json<crate::previews::routes::PreviewDto>> {
    Ok(Json(
        crate::previews::create_preview(&state, &user, track_id).await?,
    ))
}

async fn require_track_exists(state: &AppState, track_id: Uuid) -> ApiResult<()> {
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tracks WHERE id = $1)")
        .bind(track_id)
        .fetch_one(&state.db)
        .await?;
    if !exists {
        return Err(AppError::not_found("track_not_found", "Track not found"));
    }
    Ok(())
}

pub async fn is_entitled(state: &AppState, user_id: Uuid, track_id: Uuid) -> ApiResult<bool> {
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS (SELECT 1 FROM user_library WHERE user_id = $1 AND track_id = $2)",
    )
    .bind(user_id)
    .bind(track_id)
    .fetch_one(&state.db)
    .await?)
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/search", get(search_local))
        .route("/search/remote", get(search_remote))
        .route("/tracks", get(list_tracks))
        .route("/tracks/resolve", post(resolve_track))
        .route("/tracks/{track_id}", get(get_track))
        .route("/tracks/{track_id}/audio", get(track_audio))
        .route("/tracks/{track_id}/cover", get(track_cover))
        .route("/tracks/{track_id}/fetch", post(fetch_track))
        .route("/tracks/{track_id}/preview", post(create_preview))
        .route(
            "/tracks/{track_id}/save",
            post(save_track).delete(unsave_track),
        )
        .route("/albums", get(list_albums))
        .route("/albums/{album_id}", get(get_album))
        .route("/albums/{album_id}/tracks", get(album_tracks))
        .route("/albums/{album_id}/cover", get(album_cover))
        .route("/artists", get(list_artists))
        .route("/artists/{artist_id}", get(get_artist))
        .route("/artists/{artist_id}/albums", get(artist_albums))
        .route("/artists/{artist_id}/tracks", get(artist_tracks))
        .route("/artists/{artist_id}/image", get(artist_image))
}

async fn track_audio(
    State(state): State<AppState>,
    user: AuthUser,
    Path(track_id): Path<Uuid>,
) -> ApiResult<Json<Vec<AudioVariantDto>>> {
    require_track_exists(&state, track_id).await?;
    Ok(Json(track_audio_variants(&state, user.id, track_id).await?))
}

#[cfg(test)]
mod tests {
    use super::ResolveRequest;
    use crate::catalog::search::TrackOrder;

    fn resolve(
        title: &str,
        artist: &str,
        album: &str,
        duration: f64,
        isrc: &str,
        deezer_id: Option<i64>,
    ) -> ResolveRequest {
        ResolveRequest {
            title: title.to_string(),
            artist: artist.to_string(),
            album: album.to_string(),
            duration,
            isrc: isrc.to_string(),
            deezer_id,
            cover: " https://cdn.example/cover.jpg ".to_string(),
            track_no: Some(3),
            year: " 2024 ".to_string(),
        }
    }

    #[test]
    fn canonical_trims_and_keeps_provider_metadata() {
        let canonical = resolve(
            "  Schwarz  ",
            " Stahlmann ",
            " Adamant ",
            190.2,
            "deu601304617",
            Some(90598833),
        )
        .into_canonical()
        .expect("valid");
        assert_eq!(canonical.title, "Schwarz");
        assert_eq!(canonical.artist, "Stahlmann");
        assert_eq!(canonical.album, "Adamant");
        assert_eq!(canonical.duration, 190.2);
        assert_eq!(canonical.isrc, "deu601304617");
        assert_eq!(canonical.deezer_id, Some(90598833));
        assert_eq!(canonical.cover, "https://cdn.example/cover.jpg");
        assert_eq!(canonical.track_no, Some(3));
        assert_eq!(canonical.year, "2024");
        assert_eq!(canonical.source, "deezer");
    }

    #[test]
    fn canonical_rejects_empty_title() {
        let err = resolve("   ", "artist", "", 10.0, "", None)
            .into_canonical()
            .expect_err("empty title must fail");
        assert_eq!(err.status(), axum::http::StatusCode::BAD_REQUEST);
    }

    #[test]
    fn canonical_normalizes_bad_duration_and_source() {
        let canonical = resolve("Song", "Artist", "", f64::NAN, "", None)
            .into_canonical()
            .expect("valid");
        assert_eq!(canonical.duration, 0.0);
        assert_eq!(canonical.source, "text");
    }

    #[test]
    fn track_order_parse_accepts_known_values_and_defaults() {
        assert_eq!(
            TrackOrder::parse(Some("added_at"), TrackOrder::Relevance),
            TrackOrder::AddedAt
        );
        assert_eq!(
            TrackOrder::parse(Some("TITLE"), TrackOrder::AddedAt),
            TrackOrder::Title
        );
        assert_eq!(
            TrackOrder::parse(Some("artist"), TrackOrder::Relevance),
            TrackOrder::Artist
        );
        assert_eq!(
            TrackOrder::parse(Some("album"), TrackOrder::Relevance),
            TrackOrder::Album
        );
        assert_eq!(
            TrackOrder::parse(Some("bogus"), TrackOrder::AddedAt),
            TrackOrder::AddedAt
        );
        assert_eq!(
            TrackOrder::parse(None, TrackOrder::Relevance),
            TrackOrder::Relevance
        );
    }
}
